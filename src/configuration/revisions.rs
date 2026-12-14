use super::{
    policy::{bad, fingerprint},
    *,
};
use serde::{Deserialize, Serialize};

const KEY: &str = "runtime.policy";
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    policy: RuntimePolicy,
    digest: String,
    request: String,
    #[serde(default)]
    restored: Option<u64>,
}
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub(super) struct History(Vec<Entry>);
impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        f.debug_struct("PolicyHistory")
            .field("revision", &self.0.len())
            .finish()
    }
}

#[derive(Clone, Serialize, Debug, PartialEq, Eq)]
pub struct PolicyRevision {
    pub revision: u64,
    pub digest: String,
    pub restored: Option<u64>,
}
impl History {
    pub(super) fn read(
        file: &ConfigFile,
        base: RetrievalConfig,
    ) -> Result<Self, ConfiguredRuntimeError> {
        let Some(object) = file.object(KEY) else {
            return Ok(Self::default());
        };
        if object.schema != 1 || object.flags != 0 {
            return Err(invalid(KEY));
        }
        let history: Self = serde_json::from_slice(&object.payload).map_err(|_| invalid(KEY))?;
        let mut requests = std::collections::BTreeSet::new();
        let mut contracts = std::collections::BTreeMap::new();
        for (i, entry) in history.0.iter().enumerate() {
            for c in &entry.policy.contracts {
                let content = fingerprint(c);
                if contracts
                    .insert(c.key(), content.clone())
                    .is_some_and(|previous| previous != content)
                {
                    return Err(invalid(KEY));
                }
            }
            if let Some(restored) = entry.restored {
                let expected = if restored == 0 {
                    RuntimePolicy::default().digest()
                } else {
                    history
                        .0
                        .get(..i)
                        .and_then(|prior| prior.get((restored - 1) as usize))
                        .ok_or(invalid(KEY))?
                        .digest
                        .clone()
                };
                if expected != entry.digest {
                    return Err(invalid(KEY));
                }
            }
            if entry.digest != entry.policy.digest()
                || !requests.insert(&entry.request)
                || entry.restored.is_some_and(|r| r > i as u64)
            {
                return Err(invalid(KEY));
            }
        }
        history
            .0
            .last()
            .ok_or(invalid(KEY))?
            .policy
            .validate(base)?;
        Ok(history)
    }
}
impl ReliquaryConfig {
    pub fn policy(&self) -> &RuntimePolicy {
        static DEFAULT: std::sync::LazyLock<RuntimePolicy> =
            std::sync::LazyLock::new(RuntimePolicy::default);
        self.history.0.last().map_or(&*DEFAULT, |e| &e.policy)
    }
    pub fn policy_revision(&self) -> u64 {
        self.history.0.len() as u64
    }
    pub fn policy_history(&self) -> Vec<PolicyRevision> {
        self.history
            .0
            .iter()
            .enumerate()
            .map(|(i, e)| PolicyRevision {
                revision: i as u64 + 1,
                digest: e.digest.clone(),
                restored: e.restored,
            })
            .collect()
    }
    pub fn policy_at(&self, revision: u64) -> Result<RuntimePolicy, ConfiguredRuntimeError> {
        if revision == 0 {
            return Ok(RuntimePolicy::default());
        }
        self.history
            .0
            .get((revision - 1) as usize)
            .map(|e| e.policy.clone())
            .ok_or(bad("unknown policy revision"))
    }
    pub fn preview_policy(
        &self,
        policy: &RuntimePolicy,
        owner: Option<crate::OwnerId>,
    ) -> Result<serde_json::Value, ConfiguredRuntimeError> {
        crate::ConfiguredRuntime::new(self.file.bind()?, self.retrieval)
            .with_policy(policy.clone())?;
        let before = self.policy().effective(owner, self.retrieval)?;
        let after = policy.effective(owner, self.retrieval)?;
        let impact = ["systems", "operations", "limits", "retrieval", "archive"]
            .into_iter()
            .filter(|k| before[*k] != after[*k])
            .collect::<Vec<_>>();
        Ok(
            serde_json::json!({"revision":self.policy_revision(),"digest":policy.digest(),"before":before,"after":after,
        "changed":impact,"archive_policy_changed":before["archive"]!=after["archive"],"activation":"rebind_runtime"}),
        )
    }
    pub fn apply_policy(
        &mut self,
        policy: RuntimePolicy,
        expected: u64,
        digest: &str,
        request: &str,
    ) -> Result<PolicyRevision, ConfiguredRuntimeError> {
        self.commit_policy(policy, expected, digest, request, None)
    }
    pub fn rollback_policy(
        &mut self,
        target: u64,
        expected: u64,
        digest: &str,
        request: &str,
    ) -> Result<PolicyRevision, ConfiguredRuntimeError> {
        self.commit_policy(
            self.policy_at(target)?,
            expected,
            digest,
            request,
            Some(target),
        )
    }
    fn commit_policy(
        &mut self,
        policy: RuntimePolicy,
        expected: u64,
        digest: &str,
        request: &str,
        restored: Option<u64>,
    ) -> Result<PolicyRevision, ConfiguredRuntimeError> {
        if request.is_empty() || request.len() > 128 || !request.is_ascii() {
            return Err(bad("invalid policy request ID"));
        }
        policy.validate(self.retrieval)?;
        if digest != policy.digest() {
            return Err(bad("policy digest does not match preview"));
        }
        let request = fingerprint(&request);
        if let Some((i, prior)) = self
            .history
            .0
            .iter()
            .enumerate()
            .find(|(_, e)| e.request == request)
        {
            if prior.digest != digest || prior.restored != restored || expected != i as u64 {
                return Err(bad("policy request ID already used"));
            }
            return Ok(self.policy_history()[i].clone());
        }
        if expected != self.policy_revision() {
            return Err(bad("policy revision conflict"));
        }
        for c in &policy.contracts {
            if self
                .history
                .0
                .iter()
                .flat_map(|e| &e.policy.contracts)
                .any(|old| old.key() == c.key() && fingerprint(old) != fingerprint(c))
            {
                return Err(bad("contract revision already bound to other content"));
            }
        }
        crate::ConfiguredRuntime::new(self.file.bind()?, self.retrieval)
            .with_policy(policy.clone())?;
        let mut history = self.history.clone();
        history.0.push(Entry {
            policy,
            digest: digest.to_owned(),
            request,
            restored,
        });
        let object = ConfigObject {
            schema: 1,
            flags: 0,
            payload: serde_json::to_vec(&history).map_err(|_| invalid(KEY))?,
        };
        self.file.save_product_object(KEY, object)?;
        self.history = history;
        Ok(PolicyRevision {
            revision: self.policy_revision(),
            digest: digest.to_owned(),
            restored,
        })
    }
}
