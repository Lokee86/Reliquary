//! Versioned overrides. Defaults are resolved when an owner is selected.
use super::{ConfiguredRuntimeError as Error, RetrievalConfig};
use serde::{
    Deserialize, Deserializer, Serialize,
    de::{MapAccess, Visitor},
};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

mod contracts;
mod schema;
pub use contracts::InferenceContract;
pub(crate) use contracts::{BoundContract, operation};
pub const MAX_PRESET_BYTES: usize = 512 * 1024;
pub(crate) fn bad(reason: &'static str) -> Error {
    Error::Invalid {
        route: "runtime.policy",
        reason,
    }
}
pub(crate) fn fingerprint(value: &impl Serialize) -> String {
    blake3::hash(&serde_json::to_vec(value).expect("validated policy"))
        .to_hex()
        .to_string()
}

fn distinct<'de, D, T>(input: D) -> Result<BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    struct Entries<T>(std::marker::PhantomData<T>);
    impl<'de, T: Deserialize<'de>> Visitor<'de> for Entries<T> {
        type Value = BTreeMap<String, T>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("distinct option names")
        }
        fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut out = BTreeMap::new();
            while let Some((key, value)) = map.next_entry::<String, T>()? {
                if out.insert(key, value).is_some() {
                    return Err(serde::de::Error::custom("duplicate policy key"));
                }
            }
            Ok(out)
        }
    }
    input.deserialize_map(Entries(std::marker::PhantomData))
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SystemMode {
    #[default]
    Automatic,
    Manual,
    Off,
}

pub const SYSTEMS: &[&str] = &[
    "insomnia",
    "dream",
    "entity_extraction",
    "entity_resolution",
    "identity",
    "relationships",
    "perception",
    "ego",
    "vectors",
    "archive",
    "retrieval",
    "memory_context",
];
/// Optional outbound redaction, inherited from the all-systems policy unless overridden.
/// Provider selectors use exact, lowercase hostnames. Unknown downstream recipients fail closed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RedactionSettings {
    pub credentials: bool,
    pub pii: bool,
    pub include_providers: Vec<String>,
    pub exclude_providers: Vec<String>,
    #[serde(
        default,
        deserialize_with = "distinct",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub provider_overrides: BTreeMap<String, RedactionCategoryOverride>,
}

/// Override one or both categories for a particular selected provider.
/// Missing categories inherit the enclosing redaction policy.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RedactionCategoryOverride {
    pub credentials: Option<bool>,
    pub pii: Option<bool>,
}
impl RedactionSettings {
    fn validate(&self) -> Result<(), Error> {
        let valid = |name: &str| {
            !name.is_empty()
                && !name.ends_with('.')
                && name.len() <= 253
                && name.bytes().all(|c| {
                    c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'.' | b'-' | b':')
                })
        };
        let valid_list = |names: &[String]| {
            names.len() <= 128
                && names.iter().all(|n| valid(n))
                && names.iter().collect::<BTreeSet<_>>().len() == names.len()
        };
        range(
            valid_list(&self.include_providers)
                && valid_list(&self.exclude_providers)
                && self.provider_overrides.len() <= 128
                && self.provider_overrides.keys().all(|name| valid(name)),
            "invalid redaction provider filters",
        )
    }
    fn eligible(&self, host: &str) -> bool {
        !self.exclude_providers.iter().any(|p| p == host)
            && (self.include_providers.is_empty()
                || self.include_providers.iter().any(|p| p == host))
    }
    fn direct(&self, host: &str) -> (bool, bool) {
        if !self.eligible(host) {
            return (false, false);
        }
        let selected = self.provider_overrides.get(host);
        (
            selected
                .and_then(|p| p.credentials)
                .unwrap_or(self.credentials),
            selected.and_then(|p| p.pii).unwrap_or(self.pii),
        )
    }
    /// Determine the actual required categories before transmission. For an
    /// unattributed host or a known aggregator, take the union over possible
    /// recipients. An absent provider identity can never select an exemption.
    pub(crate) fn effective(&self, host: Option<&str>) -> Option<Self> {
        let normalized = host.map(|h| {
            h.trim_matches(['[', ']'])
                .trim_end_matches('.')
                .to_ascii_lowercase()
        });
        let host = normalized.as_deref().filter(|h| !h.is_empty());
        let (credentials, pii) = match host {
            Some(host) if !matches!(host, "openrouter.ai" | "api.openrouter.ai") => {
                self.direct(host)
            }
            _ => {
                let mut categories = if self.include_providers.is_empty() {
                    (self.credentials, self.pii)
                } else {
                    (false, false)
                };
                for possible in self
                    .include_providers
                    .iter()
                    .chain(self.provider_overrides.keys())
                {
                    let (credentials, pii) = self.direct(possible);
                    categories.0 |= credentials;
                    categories.1 |= pii;
                }
                // The immediate router is itself a possible recipient.
                if let Some(host) = host {
                    let (credentials, pii) = self.direct(host);
                    categories.0 |= credentials;
                    categories.1 |= pii;
                }
                categories
            }
        };
        (credentials || pii).then(|| Self {
            credentials,
            pii,
            ..Default::default()
        })
    }
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SystemSettings {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redaction: Option<RedactionSettings>,
    pub mode: Option<SystemMode>,
    pub workers: Option<usize>,
    pub pool_size: Option<usize>,
    pub candidates_per_source: Option<usize>,
    pub maintenance_interval_ms: Option<u64>,
    pub max_episodes: Option<usize>,
    pub lease_duration_ms: Option<u64>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OperationSettings {
    pub route: Option<String>,
    pub contract: Option<String>,
    pub max_input_bytes: Option<usize>,
    pub max_output_bytes: Option<usize>,
    pub max_output_tokens: Option<usize>,
    pub timeout_ms: Option<u64>,
    pub temperature: Option<f64>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct InferenceLimits {
    pub inference_in_flight: Option<usize>,
    pub background_in_flight: Option<usize>,
    pub max_requests: Option<usize>,
    pub wait_timeout_ms: Option<u64>,
    #[serde(deserialize_with = "distinct")]
    pub models: BTreeMap<String, usize>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct ArchiveSettings {
    pub turns: Option<usize>,
    pub overlap: Option<usize>,
    pub passage_bytes: Option<usize>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RetrievalSettings {
    pub candidate_limit: Option<usize>,
    pub result_limit: Option<usize>,
    pub lexical_weight: Option<f64>,
    pub semantic_weight: Option<f64>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct OwnerPolicy {
    #[serde(deserialize_with = "distinct")]
    pub systems: BTreeMap<String, SystemSettings>,
    #[serde(deserialize_with = "distinct")]
    pub operations: BTreeMap<String, OperationSettings>,
    pub archive: ArchiveSettings,
    pub retrieval: RetrievalSettings,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimePolicy {
    pub format_version: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redaction: Option<RedactionSettings>,
    #[serde(default)]
    pub limits: InferenceLimits,
    #[serde(default, deserialize_with = "distinct")]
    pub systems: BTreeMap<String, SystemSettings>,
    #[serde(default, deserialize_with = "distinct")]
    pub operations: BTreeMap<String, OperationSettings>,
    #[serde(default)]
    pub archive: ArchiveSettings,
    #[serde(default)]
    pub retrieval: RetrievalSettings,
    #[serde(default, deserialize_with = "distinct")]
    pub owners: BTreeMap<String, OwnerPolicy>,
    #[serde(default)]
    pub contracts: Vec<InferenceContract>,
    #[serde(default, deserialize_with = "distinct")]
    pub routes: BTreeMap<String, String>,
}

impl Default for RuntimePolicy {
    fn default() -> Self {
        Self {
            format_version: 1,
            redaction: None,
            limits: Default::default(),
            systems: Default::default(),
            operations: Default::default(),
            archive: Default::default(),
            retrieval: Default::default(),
            owners: Default::default(),
            contracts: vec![],
            routes: Default::default(),
        }
    }
}

#[derive(Clone)]
pub(crate) struct Resolved {
    pub redaction: Option<RedactionSettings>,
    pub systems: BTreeMap<String, SystemSettings>,
    pub operations: BTreeMap<String, OperationSettings>,
    pub retrieval: RetrievalConfig,
    pub turns: usize,
    pub overlap: usize,
    pub passage_bytes: usize,
}

impl Resolved {
    pub fn redaction(&self, system: &str) -> Option<&RedactionSettings> {
        self.systems
            .get(system)
            .and_then(|s| s.redaction.as_ref())
            .or(self.redaction.as_ref())
    }
    pub fn mode(&self, name: &str) -> SystemMode {
        self.systems
            .get(name)
            .and_then(|s| s.mode)
            .unwrap_or_else(|| {
                if name == "relationships" {
                    SystemMode::Manual
                } else {
                    SystemMode::Automatic
                }
            })
    }
    pub fn workers(&self, name: &str) -> usize {
        self.systems
            .get(name)
            .and_then(|s| s.workers)
            .unwrap_or(if name == "dream" { 8 } else { 1 })
    }
}

fn range(valid: bool, why: &'static str) -> Result<(), Error> {
    if valid { Ok(()) } else { Err(bad(why)) }
}
/// Restrictions supplied by the trusted host, outside the portable preset.
#[derive(Default, Clone)]
pub struct HostRestrictions {
    pub limits: InferenceLimits,
    pub disabled_systems: BTreeSet<String>,
}

impl HostRestrictions {
    pub(crate) fn apply(&self, policy: &mut RuntimePolicy) -> Result<(), Error> {
        let limits = &mut policy.limits;
        fn cap<T: Ord + Copy>(v: &mut Option<T>, max: Option<T>) {
            if let Some(max) = max {
                *v = Some(v.map_or(max, |value| value.min(max)));
            }
        }
        cap(
            &mut limits.inference_in_flight,
            self.limits.inference_in_flight,
        );
        cap(
            &mut limits.background_in_flight,
            self.limits.background_in_flight,
        );
        cap(&mut limits.max_requests, self.limits.max_requests);
        cap(&mut limits.wait_timeout_ms, self.limits.wait_timeout_ms);
        for (name, &n) in &self.limits.models {
            limits
                .models
                .entry(name.clone())
                .and_modify(|v| *v = (*v).min(n))
                .or_insert(n);
        }
        if let Some(max) = limits.inference_in_flight {
            if let Some(bg) = &mut limits.background_in_flight {
                *bg = (*bg).min(max);
            }
            for model in limits.models.values_mut() {
                *model = (*model).min(max);
            }
        }
        for name in &self.disabled_systems {
            range(
                SYSTEMS.contains(&name.as_str()),
                "unknown host system restriction",
            )?;
            policy.systems.entry(name.clone()).or_default().mode = Some(SystemMode::Off);
            for layer in policy.owners.values_mut() {
                if let Some(settings) = layer.systems.get_mut(name) {
                    settings.mode = Some(SystemMode::Off);
                }
            }
        }
        Ok(())
    }
}

impl RuntimePolicy {
    pub fn parse(bytes: &[u8]) -> Result<Self, Error> {
        range(bytes.len() <= MAX_PRESET_BYTES, "preset too large")?;
        let policy: Self = serde_json::from_slice(bytes)
            .map_err(|_| bad("invalid format, unknown or duplicate field in preset"))?;
        policy.validate(RetrievalConfig::default())?;
        Ok(policy)
    }
    pub fn digest(&self) -> String {
        fingerprint(self)
    }
    pub fn catalog() -> Value {
        json!({"format_version":1,"modes":["automatic","manual","off"],"systems":SYSTEMS,
        "workers":{"dream":[1,8],"insomnia":[1,8],"entity_extraction":[1,16],"entity_resolution":[1,16]},"operations":contracts::OPERATIONS,
        "dream":{"pool_size":[1,128],"candidates_per_source":[1,12],"maintenance_interval_ms":[250,86400000]},
        "insomnia":{"max_episodes":[1,1024],"lease_duration_ms":[1000,86400000]},
        "archive":{"turns":8,"overlap":2,"passage_bytes":12000},
        "limits":{"inference_in_flight":[1,1024],"background_in_flight":[1,1024],"max_requests":"per runtime","wait_timeout_ms":[1,3600000]},
        "redaction":{"scope":["all_systems","system"],"categories":["credentials","pii"],"provider_filters":["include_providers","exclude_providers"],"provider_overrides":true},"max_preset_bytes":MAX_PRESET_BYTES})
    }
    pub fn effective(
        &self,
        owner: Option<crate::OwnerId>,
        base: RetrievalConfig,
    ) -> Result<Value, Error> {
        self.validate(base)?;
        let owner = owner.map(|id| id.to_string());
        let local = owner.as_ref().and_then(|id| self.owners.get(id));
        let r = self.resolve(local, base)?;
        let systems = SYSTEMS
            .iter()
            .map(|&s| {
                let origin = |get: fn(&SystemSettings) -> bool| {
                    if local.is_some_and(|v| v.systems.get(s).is_some_and(get)) {
                        "owner"
                    } else if self.systems.get(s).is_some_and(get) {
                        "profile"
                    } else {
                        "default"
                    }
                };
                let mut v = json!({"mode":r.mode(s),"origin":origin(|o|o.mode.is_some())});
                if matches!(
                    s,
                    "dream" | "insomnia" | "entity_extraction" | "entity_resolution"
                ) {
                    v["workers"] = json!(r.workers(s));
                    v["workers_origin"] = json!(origin(|o| o.workers.is_some()));
                }
                v["redaction"] = json!(r.redaction(s));
                v["redaction_origin"] =
                    json!(
                        if self.systems.get(s).is_some_and(|s| s.redaction.is_some()) {
                            "system"
                        } else if self.redaction.is_some() {
                            "all_systems"
                        } else {
                            "legacy_default"
                        }
                    );
                let settings = r.systems.get(s).cloned().unwrap_or_default();
                if s == "dream" {
                    v["pool_size"] = json!(settings.pool_size.unwrap_or(128));
                    v["candidates_per_source"] =
                        json!(settings.candidates_per_source.unwrap_or(12));
                    v["maintenance_interval_ms"] =
                        json!(settings.maintenance_interval_ms.unwrap_or(250));
                } else if s == "insomnia" {
                    v["max_episodes"] = json!(settings.max_episodes.unwrap_or(1024));
                    v["lease_duration_ms"] = json!(settings.lease_duration_ms.unwrap_or(120000));
                }
                (s, v)
            })
            .collect::<BTreeMap<_, _>>();
        Ok(
            json!({"owner":owner,"digest":self.digest(),"systems":systems,"operations":r.operations,
        "limits":self.limits,"archive":{"turns":r.turns,"overlap":r.overlap,"passage_bytes":r.passage_bytes},
        "retrieval":{"candidate_limit":r.retrieval.candidate_limit,"result_limit":r.retrieval.result_limit,
          "lexical_weight":r.retrieval.lexical_weight,"semantic_weight":r.retrieval.semantic_weight}}),
        )
    }
    pub(crate) fn validate(&self, base: RetrievalConfig) -> Result<(), Error> {
        range(self.format_version == 1, "unsupported policy version")?;
        let limits = &self.limits;
        let max = limits.inference_in_flight.unwrap_or(1024);
        range(
            (1..=1024).contains(&max)
                && (1..=max).contains(&limits.background_in_flight.unwrap_or(max))
                && limits.models.iter().all(|(id, limit)| {
                    !id.is_empty() && id.len() <= 256 && (1..=max).contains(limit)
                }),
            "invalid concurrent request limits",
        )?;
        range(
            limits.max_requests != Some(0)
                && (1..=3600000).contains(&limits.wait_timeout_ms.unwrap_or(60000)),
            "invalid request budget or wait timeout",
        )?;
        let mut ids = BTreeSet::new();
        for c in &self.contracts {
            c.validate()?;
            range(ids.insert(c.key()), "duplicate contract revision")?;
        }
        for (alias, slot) in &self.routes {
            range(
                contracts::identifier(alias) && !contracts::slot(alias) && contracts::slot(slot),
                "invalid route alias or slot",
            )?;
        }
        self.resolve(None, base)?;
        for (id, layer) in &self.owners {
            range(
                id.parse::<crate::OwnerId>()
                    .is_ok_and(|v| v.to_string() == *id),
                "owner must be 32 lowercase hexadecimal digits",
            )?;
            self.resolve(Some(layer), base)?;
        }
        range(
            serde_json::to_vec(self)
                .map_err(|_| bad("invalid preset"))?
                .len()
                <= MAX_PRESET_BYTES,
            "expanded preset too large",
        )
    }
    pub(crate) fn resolve(
        &self,
        local: Option<&OwnerPolicy>,
        base: RetrievalConfig,
    ) -> Result<Resolved, Error> {
        let redaction = self.redaction.clone();
        if let Some(settings) = &redaction {
            settings.validate()?;
        }
        let mut systems = self.systems.clone();
        let mut operations = self.operations.clone();
        let mut archive = self.archive.clone();
        let mut retrieval = self.retrieval.clone();
        macro_rules! inherit {
            ($to:ident,$from:expr,$($field:ident),+) => { $( if let Some(value)=&$from.$field {$to.$field=Some(value.clone());} )+ };
        }
        if let Some(local) = local {
            for (name, s) in &local.systems {
                range(
                    s.redaction.is_none(),
                    "redaction is a profile/system policy, not an owner override",
                )?;
                let target = systems.entry(name.clone()).or_default();
                inherit!(
                    target,
                    s,
                    mode,
                    workers,
                    pool_size,
                    candidates_per_source,
                    maintenance_interval_ms,
                    max_episodes,
                    lease_duration_ms
                );
            }
            for (name, o) in &local.operations {
                let target = operations.entry(name.clone()).or_default();
                inherit!(
                    target,
                    o,
                    route,
                    contract,
                    max_input_bytes,
                    max_output_bytes,
                    max_output_tokens,
                    timeout_ms,
                    temperature
                );
            }
            inherit!(archive, local.archive, turns, overlap, passage_bytes);
            inherit!(
                retrieval,
                local.retrieval,
                candidate_limit,
                result_limit,
                lexical_weight,
                semantic_weight
            );
        }
        for (name, s) in &systems {
            range(SYSTEMS.contains(&name.as_str()), "unknown system")?;
            if let Some(settings) = &s.redaction {
                settings.validate()?;
            }
            range(
                name != "relationships" || s.mode != Some(SystemMode::Automatic),
                "automatic Relationships requires a proposal source",
            )?;
            range(
                s.pool_size
                    .is_none_or(|n| name == "dream" && (1..=128).contains(&n))
                    && s.candidates_per_source
                        .is_none_or(|n| name == "dream" && (1..=12).contains(&n))
                    && s.maintenance_interval_ms
                        .is_none_or(|n| name == "dream" && (250..=86_400_000).contains(&n)),
                "invalid Dream quota or maintenance interval",
            )?;
            range(
                s.max_episodes
                    .is_none_or(|n| name == "insomnia" && (1..=1024).contains(&n))
                    && s.lease_duration_ms
                        .is_none_or(|n| name == "insomnia" && (1000..=86_400_000).contains(&n)),
                "invalid Insomnia batch or lease",
            )?;
            if let Some(workers) = s.workers {
                range(
                    match name.as_str() {
                        "insomnia" | "dream" => (1..=8).contains(&workers),
                        "entity_extraction" | "entity_resolution" => (1..=16).contains(&workers),
                        _ => false,
                    },
                    "workers supported for Dream and Insomnia in 1..=8, and Entity stages in 1..=16",
                )?;
            }
        }
        for (name, o) in &mut operations {
            if let Some(slot) = &mut o.route {
                if let Some(resolved) = self.routes.get(slot) {
                    *slot = resolved.clone();
                }
            }
            contracts::validate_operation(name, o, &self.contracts)?;
        }
        let turns = archive.turns.unwrap_or(8);
        let overlap = archive.overlap.unwrap_or(2);
        let passage_bytes = archive.passage_bytes.unwrap_or(12000);
        range(
            (1..=1024).contains(&turns)
                && overlap < turns
                && (256..=12000).contains(&passage_bytes),
            "invalid Archive window, overlap or passage limit",
        )?;
        let retrieval = RetrievalConfig {
            candidate_limit: retrieval.candidate_limit.unwrap_or(base.candidate_limit),
            result_limit: retrieval.result_limit.unwrap_or(base.result_limit),
            lexical_weight: retrieval.lexical_weight.unwrap_or(base.lexical_weight),
            semantic_weight: retrieval.semantic_weight.unwrap_or(base.semantic_weight),
        };
        reliquary_retrieval::validate_hybrid_request("policy", retrieval)
            .map_err(|_| bad("invalid retrieval weights or limits"))?;
        Ok(Resolved {
            redaction,
            systems,
            operations,
            retrieval,
            turns,
            overlap,
            passage_bytes,
        })
    }
}
