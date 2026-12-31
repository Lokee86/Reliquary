use reliquary_memory_core::{
    MemoryBodyId, MemoryDraft, MemoryId, MemoryRecord, MemorySourceRef, memory_body_id, memory_id,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub const FOREIGN_AUTHORITY_KIND: &str = "foreign";
pub(crate) const RECEIPT_MARKER: &[u8; 8] = b"RELFMEM1";
pub(crate) const COHORT_MARKER: &[u8; 8] = b"RELFCOH1";
pub(crate) const RETIREMENT_MARKER: &[u8; 8] = b"RELFMRT1";
pub(crate) const REDACTED_RECEIPT_MARKER: &[u8; 8] = b"RELFMEM2";
pub(crate) const FRESHNESS_BIRTH_MARKER: &[u8; 8] = b"RELFFB01";
const MAX_COHORT_MEMBERS: usize = 10_000;
const MAX_COHORT_BYTES: usize = 8 * 1024 * 1024;
const VERSION: u8 = 1;
const MAX_SOURCE_EVIDENCE: usize = 4096;
const MAX_FOREIGN_BODY: usize = 128 * 1024;
const MAX_RECEIPT: usize = 20 * 1024;

/// Foreign authority is not a native assertion, adoption, correction or
/// retention. Only an independently admitted source-evidence path may later
/// establish native authority. Attribution remains in source_evidence_json.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ForeignAuthority {
    Unknown,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum ForeignOwnerScope {
    Project,
    User,
}

/// The source identity is stable under changes of operator or export page.
/// It is deliberately distinct from a native Memory created by Insomnia.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignSourceIdentity {
    pub system: String,
    pub namespace: String,
    pub record_id: String,
}

fn identifier(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 4096 && !value.chars().any(char::is_control)
}

fn contains_vector_field(value: &serde_json::Value) -> bool {
    match value {
        serde_json::Value::Object(row) => row.iter().any(|(key, val)| {
            matches!(
                key.to_ascii_lowercase().as_str(),
                "embedding" | "embeddings" | "vector" | "vectors"
            ) || contains_vector_field(val)
        }),
        serde_json::Value::Array(values) => values.iter().any(contains_vector_field),
        _ => false,
    }
}

impl ForeignSourceIdentity {
    pub fn memory_mutation_id(&self, owner: [u8; 16]) -> Result<String, String> {
        if !identifier(&self.system) || !identifier(&self.namespace) || !identifier(&self.record_id)
        {
            return Err("invalid foreign identity".into());
        }
        let encoded = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        let mut digest = Sha256::new();
        digest.update(b"reliquary-foreign-memory-v1\0");
        digest.update(owner);
        digest.update(encoded);
        Ok(format!("foreign-memory:{:x}", digest.finalize()))
    }
}

/// Verified source-inventory evidence only. Native reconciliation must
/// still check destination Entity identity and source-body revision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignEntityEvidence {
    pub entity_id: String,
    pub label: String,
    pub kind: String,
    pub source_scope: [Option<String>; 3],
    pub span: Option<[u32; 2]>,
}

/// Exact source-body evidence for a narrowly scoped classification decision.
/// Authority is intentionally not a permitted field of a foreign decision.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignClassificationDecision {
    pub field: String,
    pub value: String,
    pub span: [u32; 2],
    pub model: String,
    pub route_contract_digest: Option<[u8; 32]>,
}

/// Passive immutable receipt contract. This is intentionally not publication
/// authority: a future owner writer must validate the source, mapping, grant,
/// current owner state and birth before persisting an accepted receipt.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignMemoryReceipt {
    version: u8,
    owner: [u8; 16],
    admitted_by: String,
    source: ForeignSourceIdentity,
    scope: ForeignOwnerScope,
    source_evidence_json: String,
    entities: Vec<ForeignEntityEvidence>,
    decisions: Vec<ForeignClassificationDecision>,
    memory_id: MemoryId,
    body_id: MemoryBodyId,
    authority: ForeignAuthority,
    category: Option<String>,
    memory_type: Option<String>,
    temporal_status: Option<String>,
    created_at_ns: i64,
    updated_at_ns: i64,
}

impl ForeignMemoryReceipt {
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        owner: [u8; 16],
        admitted_by: &str,
        source: ForeignSourceIdentity,
        scope: ForeignOwnerScope,
        source_evidence_json: String,
        content: &str,
        entities: Vec<ForeignEntityEvidence>,
        decisions: Vec<ForeignClassificationDecision>,
        category: Option<String>,
        memory_type: Option<String>,
        temporal_status: Option<String>,
        created_at_ns: i64,
        updated_at_ns: i64,
    ) -> Result<Self, String> {
        let memory_id = memory_id(&source.memory_mutation_id(owner)?);
        // A Mem0 Memory does not possess a native title. Preserve the body
        // verbatim and leave title absent (empty), rather than invent content.
        let body_id = memory_body_id("", content);
        let result = Self {
            version: VERSION,
            owner,
            admitted_by: admitted_by.into(),
            source,
            scope,
            source_evidence_json,
            entities,
            decisions,
            memory_id,
            body_id,
            authority: ForeignAuthority::Unknown,
            category,
            memory_type,
            temporal_status,
            created_at_ns,
            updated_at_ns,
        };
        result.validate()?;
        result.validate_spans(content)?;
        Ok(result)
    }

    pub(crate) fn validate_spans(&self, body: &str) -> Result<(), String> {
        if body.trim().is_empty() || body.len() > MAX_FOREIGN_BODY {
            return Err("invalid foreign memory body size".into());
        }
        for decision in &self.decisions {
            let [start, end] = decision.span;
            if body
                .get(start as usize..end as usize)
                .is_none_or(|quote| quote.trim().is_empty())
            {
                return Err("foreign classification has no exact source span".into());
            }
        }
        for entity in &self.entities {
            if let Some([start, end]) = entity.span {
                let mut hits = body
                    .match_indices(&entity.label)
                    .filter(|(start, matched)| {
                        let end = *start + matched.len();
                        !body[..*start]
                            .chars()
                            .next_back()
                            .is_some_and(char::is_alphanumeric)
                            && !body[end..]
                                .chars()
                                .next()
                                .is_some_and(char::is_alphanumeric)
                    });
                if hits
                    .next()
                    .map(|(start, matched)| [start as u32, (start + matched.len()) as u32])
                    != Some([start, end])
                    || hits.next().is_some()
                    || body.get(start as usize..end as usize) != Some(entity.label.as_str())
                {
                    return Err("foreign entity span does not match its source body".into());
                }
            }
        }
        Ok(())
    }

    pub fn verified_entity_key(&self, source_id: &str, span: [u32; 2]) -> Result<[u8; 32], String> {
        let mut matches = self
            .entities
            .iter()
            .filter(|evidence| evidence.span == Some(span));
        let evidence = matches.next().ok_or("foreign entity has no exact anchor")?;
        if matches.next().is_some() || evidence.entity_id != source_id {
            return Err("foreign entity anchor is ambiguous or source ID differs".into());
        }
        let mut hash = Sha256::new();
        hash.update(b"reliquary-foreign-source-entity-v1");
        hash.update(
            serde_json::to_vec(&(
                &self.source.system,
                &self.source.namespace,
                &evidence.source_scope,
                &evidence.entity_id,
            ))
            .map_err(|e| e.to_string())?,
        );
        Ok(hash.finalize().into())
    }
    pub fn entity_evidence(&self) -> &[ForeignEntityEvidence] {
        &self.entities
    }

    pub fn memory_id(&self) -> MemoryId {
        self.memory_id
    }
    pub fn body_id(&self) -> MemoryBodyId {
        self.body_id
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != VERSION
            || !identifier(&self.admitted_by)
            || self.memory_id != memory_id(&self.source.memory_mutation_id(self.owner)?)
            || self.source_evidence_json.len() > MAX_SOURCE_EVIDENCE
            || self.created_at_ns < 0
            || self.updated_at_ns < self.created_at_ns
        {
            return Err("invalid foreign source receipt".into());
        }
        let mut value: serde_json::Value =
            serde_json::from_str(&self.source_evidence_json).map_err(|e| e.to_string())?;
        value.sort_all_objects();
        if !value.is_object()
            || serde_json::to_string(&value).map_err(|e| e.to_string())?
                != self.source_evidence_json
            || value.get("id").and_then(serde_json::Value::as_str)
                != Some(self.source.record_id.as_str())
            || value.get("namespace").and_then(serde_json::Value::as_str)
                != Some(self.source.namespace.as_str())
            || contains_vector_field(&value)
        {
            return Err("invalid canonical foreign evidence".into());
        }
        let user_id = value.get("user_id").and_then(serde_json::Value::as_str);
        if matches!(self.scope, ForeignOwnerScope::User) != user_id.is_some() {
            return Err("foreign scope does not match source identity".into());
        }
        let scope = ["user_id", "agent_id", "run_id"]
            .map(|key| value.get(key).and_then(serde_json::Value::as_str));
        if self.entities.len() > 128
            || self.entities.iter().any(|entity| {
                !identifier(&entity.entity_id)
                    || !identifier(&entity.label)
                    || !identifier(&entity.kind)
                    || entity.source_scope.each_ref().map(Option::as_deref) != scope
                    || entity.span.is_some_and(|[start, end]| start >= end)
            })
        {
            return Err("invalid foreign entity evidence".into());
        }
        let category = [
            "fact",
            "preference",
            "decision",
            "instruction",
            "relationship",
            "constraint",
            "correction",
            "commitment",
        ];
        let kind = [
            "identity",
            "education",
            "employment",
            "location",
            "possession",
            "health",
            "finance",
            "schedule",
            "communication",
            "project",
            "process",
            "product",
            "relationship",
            "other",
        ];
        if self
            .category
            .as_deref()
            .is_some_and(|v| !category.contains(&v))
            || self
                .memory_type
                .as_deref()
                .is_some_and(|v| !kind.contains(&v))
            || self
                .temporal_status
                .as_deref()
                .is_some_and(|v| !["current", "future", "historical"].contains(&v))
        {
            return Err("invalid foreign classification".into());
        }
        let mut seen = std::collections::BTreeSet::new();
        if self.decisions.len() > 3
            || self.decisions.iter().any(|decision| {
                let expected = match decision.field.as_str() {
                    "category" => self.category.as_deref(),
                    "memory_type" => self.memory_type.as_deref(),
                    "temporal_status" => self.temporal_status.as_deref(),
                    _ => None,
                };
                expected != Some(decision.value.as_str())
                    || !seen.insert(decision.field.as_str())
                    || !identifier(&decision.model)
                    || decision.span[0] >= decision.span[1]
            })
        {
            return Err("invalid foreign classification decision evidence".into());
        }
        Ok(())
    }

    /// Canonical wire bytes suitable for a future owner-local record.
    /// No writer or stage proof is implied by successful encoding.
    pub fn encode(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        let bytes = serde_json::to_vec(self).map_err(|e| e.to_string())?;
        if bytes.len() > MAX_RECEIPT {
            return Err("foreign receipt exceeds bound".into());
        }
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        if bytes.len() > MAX_RECEIPT {
            return Err("foreign receipt exceeds bound".into());
        }
        let result: Self = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
        if result.encode()? != bytes {
            return Err("noncanonical foreign receipt".into());
        }
        Ok(result)
    }

    pub fn digest(&self) -> Result<[u8; 32], String> {
        let mut digest = Sha256::new();
        digest.update(b"reliquary-foreign-memory-receipt-v1\0");
        digest.update(self.encode()?);
        Ok(digest.finalize().into())
    }

    pub(crate) fn owner(&self) -> [u8; 16] {
        self.owner
    }
    pub(crate) fn scope(&self) -> ForeignOwnerScope {
        self.scope
    }
    pub(crate) fn admitted_by(&self) -> &str {
        &self.admitted_by
    }

    /// A retry by another authorized operator preserves the first admission
    /// rather than rewriting provenance.
    pub fn equivalent_source(&self, other: &Self) -> bool {
        let mut comparison = other.clone();
        comparison.admitted_by = self.admitted_by.clone();
        &comparison == self
    }

    fn source_ref(&self) -> Result<MemorySourceRef, String> {
        let owner_id: String = self
            .owner
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let digest: String = self
            .digest()?
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        Ok(MemorySourceRef {
            owner_id,
            // The importing operator is not a native source principal.
            principal_id: None,
            source_episode_id: [0; 32],
            source_node_id: format!("foreign-receipt:{digest}"),
            content_source_conversation_id: None,
            content_source_node_id: None,
            grounding_source_conversation_id: None,
            grounding_source_node_id: None,
        })
    }

    pub(crate) fn draft(&self, content: &str) -> Result<MemoryDraft, String> {
        self.validate()?;
        self.validate_spans(content)?;
        if !self.matches_body("", content) {
            return Err("foreign Memory body does not match receipt".into());
        }
        let source = self.source_ref()?;
        Ok(MemoryDraft {
            title: String::new(),
            content: content.into(),
            category: self
                .category
                .clone()
                .ok_or("foreign category is not classified")?,
            memory_type: self
                .memory_type
                .clone()
                .ok_or("foreign type is not classified")?,
            authority_kind: FOREIGN_AUTHORITY_KIND.into(),
            temporal_status: self
                .temporal_status
                .clone()
                .unwrap_or_else(|| "unknown".into()),
            scope: match self.scope {
                ForeignOwnerScope::Project => "project",
                ForeignOwnerScope::User => "user",
            }
            .into(),
            lifecycle_state: "extracted".into(),
            archived: false,
            parent_id: None,
            superseded_by: None,
            source_node_id: Some(source.source_node_id.clone()),
            content_source_conversation_id: None,
            content_source_node_id: None,
            grounding_source_conversation_id: None,
            grounding_source_node_id: None,
            source_episode_id: None,
            source_ref: Some(source),
            source_time_ns: None,
            temporal_inference: None,
            mutation_id: self.source.memory_mutation_id(self.owner)?,
            created_at_ns: self.created_at_ns,
            updated_at_ns: self.updated_at_ns,
        })
    }

    pub(crate) fn verifies_birth(&self, record: &MemoryRecord) -> Result<bool, String> {
        Ok(record.id == self.memory_id
            && record.revision == 1
            && record.body_id == self.body_id
            && record.authority_kind == FOREIGN_AUTHORITY_KIND
            && self.category.as_deref() == Some(record.category.as_str())
            && self.memory_type.as_deref() == Some(record.memory_type.as_str())
            && self.temporal_status.as_deref().unwrap_or("unknown") == record.temporal_status
            && record.scope
                == match self.scope {
                    ForeignOwnerScope::Project => "project",
                    ForeignOwnerScope::User => "user",
                }
            && record.lifecycle_state == "extracted"
            && !record.archived
            && record.parent_id.is_none()
            && record.superseded_by.is_none()
            && record.source_episode_id.is_none()
            && record.source_time_ns.is_none()
            && record.content_source_conversation_id.is_none()
            && record.content_source_node_id.is_none()
            && record.grounding_source_conversation_id.is_none()
            && record.grounding_source_node_id.is_none()
            && record.temporal_inference.is_none()
            && record.created_at_ns == self.created_at_ns
            && record.updated_at_ns == self.updated_at_ns
            && record.mutation_id == self.source.memory_mutation_id(self.owner)?
            && record.source_ref.as_ref() == Some(&self.source_ref()?)
            && record.source_node_id
                == record
                    .source_ref
                    .as_ref()
                    .map(|source| source.source_node_id.clone()))
    }

    /// Raw source identity/body/metadata fingerprint independent of operator
    /// and subsequent classification decisions.
    /// Compare the stable source evidence only; an existing accepted decision
    /// is retained rather than rerunning its classification on a duplicate.
    pub fn same_source(&self, other: &Self) -> Result<bool, String> {
        Ok(self.source_fingerprint()? == other.source_fingerprint()?)
    }

    pub(crate) fn source_fingerprint(&self) -> Result<[u8; 32], String> {
        let mut raw = self.clone();
        raw.admitted_by = "foreign-source".into();
        raw.category = None;
        raw.memory_type = None;
        raw.temporal_status = None;
        raw.decisions.clear();
        raw.digest()
    }

    pub fn matches_body(&self, title: &str, content: &str) -> bool {
        self.body_id == memory_body_id(title, content)
    }
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ForeignCohortMember {
    memory_id: MemoryId,
    source_fingerprint: [u8; 32],
}

/// Distinct foreign source admission coordinate, measured at the physical
/// owner prefix; zero is valid for empty owners. No source timestamps or
/// fabricated Archive turns participate. A REL uses the exact Archive cut;
/// a PHY uses the count of physically admitted local Dream settlements.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ForeignActivityCut {
    Rel { archive_version: u64, rel_turn: u64 },
    Phy { settled_ordinal: u64 },
}

/// Independent source cohort: it is not a native Archive/Insomnia epoch.
/// Each member binds immutable source evidence, not an eventual classification.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignCohortReceipt {
    version: u8,
    id: [u8; 32],
    owner: [u8; 16],
    admitted_by: String,
    scope: ForeignOwnerScope,
    source_sha256: [u8; 32],
    mapping_sha256: [u8; 32],
    activity_cut: Option<ForeignActivityCut>,
    members: Vec<ForeignCohortMember>,
}

impl ForeignCohortReceipt {
    pub fn prepare(
        owner: [u8; 16],
        principal: &str,
        source_sha256: [u8; 32],
        mapping_sha256: [u8; 32],
        receipts: &[ForeignMemoryReceipt],
    ) -> Result<Self, String> {
        if receipts.is_empty() || receipts.len() > MAX_COHORT_MEMBERS {
            return Err("foreign cohort member limit".into());
        }
        let scope = receipts[0].scope;
        let mut members = Vec::with_capacity(receipts.len());
        for receipt in receipts {
            if receipt.owner != owner || receipt.admitted_by != principal || receipt.scope != scope
            {
                return Err("foreign cohort member is not admitted by this owner principal".into());
            }
            members.push(ForeignCohortMember {
                memory_id: receipt.memory_id,
                source_fingerprint: receipt.source_fingerprint()?,
            });
        }
        members.sort_by_key(|member| member.memory_id);
        let mut cohort = Self {
            version: VERSION,
            id: [0; 32],
            owner,
            admitted_by: principal.into(),
            scope,
            source_sha256,
            mapping_sha256,
            activity_cut: None,
            members,
        };
        cohort.id = cohort.computed_id()?;
        cohort.validate()?;
        Ok(cohort)
    }
    pub fn id(&self) -> [u8; 32] {
        self.id
    }
    pub(crate) fn owner(&self) -> [u8; 16] {
        self.owner
    }
    pub(crate) fn scope(&self) -> ForeignOwnerScope {
        self.scope
    }
    pub(crate) fn principal(&self) -> &str {
        &self.admitted_by
    }
    pub fn admits_principal(&self, principal: &str) -> bool {
        self.admitted_by == principal
    }
    pub fn activity_cut(&self) -> Option<ForeignActivityCut> {
        self.activity_cut
    }
    pub(crate) fn bind_activity_cut(&mut self, cut: ForeignActivityCut) -> Result<(), String> {
        if self.activity_cut.is_some_and(|existing| existing != cut)
            || !matches!(
                (self.scope, cut),
                (ForeignOwnerScope::Project, ForeignActivityCut::Rel { .. })
                    | (ForeignOwnerScope::User, ForeignActivityCut::Phy { .. })
            )
        {
            return Err("foreign cohort activity cut mismatch".into());
        }
        self.activity_cut = Some(cut);
        Ok(())
    }
    pub fn member_ids(&self) -> impl Iterator<Item = MemoryId> + '_ {
        self.members.iter().map(|member| member.memory_id)
    }

    fn computed_id(&self) -> Result<[u8; 32], String> {
        let mut digest = Sha256::new();
        digest.update(b"reliquary-foreign-cohort-v1\0");
        digest.update(self.owner);
        digest.update([match self.scope {
            ForeignOwnerScope::Project => 1,
            ForeignOwnerScope::User => 2,
        }]);
        digest.update(self.source_sha256);
        digest.update(self.mapping_sha256);
        digest.update(serde_json::to_vec(&self.members).map_err(|e| e.to_string())?);
        Ok(digest.finalize().into())
    }

    fn validate(&self) -> Result<(), String> {
        if self.version != VERSION
            || !identifier(&self.admitted_by)
            || self.source_sha256 == [0; 32]
            || self.mapping_sha256 == [0; 32]
            || self.members.is_empty()
            || self.members.len() > MAX_COHORT_MEMBERS
            || self
                .members
                .windows(2)
                .any(|pair| pair[0].memory_id >= pair[1].memory_id)
            || self.id != self.computed_id()?
        {
            return Err("invalid foreign cohort receipt".into());
        }
        Ok(())
    }

    pub(crate) fn member_fingerprint(&self, id: MemoryId) -> Option<[u8; 32]> {
        let index = self
            .members
            .binary_search_by_key(&id, |member| member.memory_id)
            .ok()?;
        Some(self.members[index].source_fingerprint)
    }
    pub fn contains(&self, receipt: &ForeignMemoryReceipt) -> Result<bool, String> {
        let Ok(index) = self
            .members
            .binary_search_by_key(&receipt.memory_id, |member| member.memory_id)
        else {
            return Ok(false);
        };
        Ok(receipt.owner == self.owner
            && receipt.scope == self.scope
            && self.members[index].source_fingerprint == receipt.source_fingerprint()?)
    }

    pub(crate) fn encode_frame(&self) -> Result<Vec<u8>, String> {
        self.validate()?;
        if self.activity_cut.is_none() {
            return Err("foreign cohort has no accepted local activity cut".into());
        }
        let mut frame = COHORT_MARKER.to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        if frame.len() > MAX_COHORT_BYTES {
            return Err("foreign cohort exceeds bound".into());
        }
        Ok(frame)
    }

    pub(crate) fn decode_frame(frame: &[u8]) -> Result<Self, String> {
        if frame.len() > MAX_COHORT_BYTES || !frame.starts_with(COHORT_MARKER) {
            return Err("invalid foreign cohort frame".into());
        }
        let value: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if value.encode_frame()? != frame {
            return Err("noncanonical foreign cohort frame".into());
        }
        Ok(value)
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForeignReceiptFrame {
    pub cohort: [u8; 32],
    pub receipt: ForeignMemoryReceipt,
}

impl ForeignReceiptFrame {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        self.receipt.validate()?;
        let mut frame = RECEIPT_MARKER.to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        if frame.len() > MAX_RECEIPT {
            return Err("foreign receipt exceeds bound".into());
        }
        Ok(frame)
    }
    pub(crate) fn decode(frame: &[u8]) -> Result<Self, String> {
        if !frame.starts_with(RECEIPT_MARKER) || frame.len() > MAX_RECEIPT {
            return Err("invalid foreign receipt frame".into());
        }
        let value: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if value.encode()? != frame {
            return Err("noncanonical foreign receipt frame".into());
        }
        Ok(value)
    }
}

/// The first interpretation is an evaluated owner-local decision; later
/// exact source-ID occurrences reuse the prior accepted Entity without LLM work.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum ForeignEntityDecisionProof {
    Evaluated {
        model: String,
        route_contract_digest: Option<[u8; 32]>,
    },
    ReusedSourceId,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ForeignEntityRequest {
    pub cohort: [u8; 32],
    pub source_entity_id: Option<String>,
    pub proof: ForeignEntityDecisionProof,
    pub command: crate::EntityMentionCommit,
}

/// Exact known and newly discovered mention anchors from a bounded foreign
/// coverage evaluation. Overlapping ambiguous additions are held, not treated
/// as complete extraction; absent source inventory never means no mentions.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignEntityCoverageRequest {
    pub cohort: [u8; 32],
    pub memory: MemoryId,
    pub body: MemoryBodyId,
    pub receipt_digest: [u8; 32],
    pub model: String,
    pub route_contract_digest: Option<[u8; 32]>,
    pub known: Vec<reliquary_perception_store::MemoryEntityMentionKey>,
    pub discovered: Vec<reliquary_perception_store::MemoryEntityMentionKey>,
    pub overlapping_additions: usize,
    pub overlapping: Vec<reliquary_perception_store::MemoryEntityMentionKey>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ForeignEntityStageStatus {
    pub cohort: [u8; 32],
    pub unadmitted: usize,
    pub pending_coverage: usize,
    pub pending_resolution: usize,
    pub held_ambiguity: usize,
    pub complete: usize,
}

/// An accepted owner-local mapping, never inferred from equal names alone.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct ForeignEntityMapping {
    pub source_key: [u8; 32],
    pub entity_id: reliquary_perception_store::EntityId,
    pub entity_revision: u64,
}

/// Distinct foreign Dream frontier; no Archive Episode or native Begin is
/// implied. A physical owner prefix verifies local activity, Memory, Graph and
/// destination vector mapping cuts before any classifier runs.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignDreamBegin {
    pub owner: [u8; 16],
    pub cohort: [u8; 32],
    pub receipt_digest: [u8; 32],
    pub publication: [u8; 32],
    pub source: crate::DreamMemoryCut,
    pub candidates: Vec<crate::DreamMemoryCut>,
    pub profile: reliquary_vector_store::CompatibilityProfileId,
    pub memory_version: u64,
    pub graph_version: u64,
    pub activity: ForeignActivityCut,
}
impl ForeignDreamBegin {
    pub(crate) fn publication_id(
        owner: [u8; 16],
        cohort: [u8; 32],
        memory: MemoryId,
        receipt_digest: [u8; 32],
    ) -> [u8; 32] {
        let mut hash = Sha256::new();
        hash.update(b"reliquary-foreign-dream-v1");
        hash.update(owner);
        hash.update(cohort);
        hash.update(memory.0);
        hash.update(receipt_digest);
        hash.finalize().into()
    }
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        if self.candidates.len() > 16
            || self.publication
                != Self::publication_id(
                    self.owner,
                    self.cohort,
                    self.source.id,
                    self.receipt_digest,
                )
        {
            return Err("invalid foreign Dream frontier".into());
        }
        let mut frame = b"RELFDIN1".to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        if frame.len() > 1024 * 1024 {
            return Err("foreign Dream frontier exceeds bound".into());
        }
        Ok(frame)
    }
    pub(crate) fn decode(frame: &[u8]) -> Result<Self, String> {
        if !frame.starts_with(b"RELFDIN1") || frame.len() > 1024 * 1024 {
            return Err("invalid foreign Dream intent marker".into());
        }
        let value: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if value.encode()? != frame {
            return Err("noncanonical foreign Dream intent".into());
        }
        Ok(value)
    }
}

/// A distinct settled foreign Dream pass. The ordinary DreamBatch carrier
/// contains actual organization effects; this receipt verifies its source,
/// current result and true owner-local admission coordinate.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForeignDreamSettlement {
    pub owner: [u8; 16],
    pub cohort: [u8; 32],
    pub publication: [u8; 32],
    pub result: crate::DreamMemoryCut,
    pub activity: ForeignActivityCut,
    pub memory_version: u64,
    pub graph_version: u64,
    pub admit: bool,
}
impl ForeignDreamSettlement {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        let mut frame = b"RELFDST1".to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        Ok(frame)
    }
    pub(crate) fn decode(frame: &[u8]) -> Result<Self, String> {
        if !frame.starts_with(b"RELFDST1") || frame.len() > 4096 {
            return Err("invalid foreign Dream settlement marker".into());
        }
        let value: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if value.encode()? != frame {
            return Err("noncanonical foreign Dream settlement".into());
        }
        Ok(value)
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ForeignDreamStageStatus {
    pub cohort: [u8; 32],
    pub blocked_entity_or_birth: usize,
    pub pending: usize,
    pub frontier_pending: usize,
    pub publication_pending_settlement: usize,
    pub complete: usize,
}

/// Foreign audit output is intentionally not a native Observation/Ego or
/// an assertion of the owner's identity. References resolve to exact source
/// receipts and body coordinates; the original body is never duplicated.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForeignAuditKind {
    Perception,
    Ego,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ForeignAuditField {
    Title,
    Content,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignAuditSource {
    pub memory: crate::DreamMemoryCut,
    pub receipt_digest: [u8; 32],
    pub archived: bool,
    pub title_bytes: u32,
    pub content_bytes: u32,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignAuditCapture {
    pub owner: [u8; 16],
    pub cohort: [u8; 32],
    pub scope: ForeignOwnerScope,
    pub memory_version: u64,
    pub graph_version: u64,
    pub sources: Vec<ForeignAuditSource>,
}
#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignAuditCitation {
    pub memory: MemoryId,
    pub receipt_digest: [u8; 32],
    pub body: MemoryBodyId,
    pub revision: u64,
    pub field: ForeignAuditField,
    pub span: [u32; 2],
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignAuditOutput {
    pub statement: String,
    pub subject: Option<String>,
    pub status: String,
    pub time_scope: String,
    pub citations: Vec<ForeignAuditCitation>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignAuditReceipt {
    pub capture: ForeignAuditCapture,
    pub kind: ForeignAuditKind,
    pub routes: Vec<String>,
    pub route_contract_digests: Vec<Option<[u8; 32]>>,
    pub exposure: Vec<ForeignAuditCitation>,
    pub outputs: Vec<ForeignAuditOutput>,
}
impl ForeignAuditReceipt {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        if self.capture.sources.is_empty()
            || self.capture.sources.len() > 125
            || self.routes.len() > 4
            || self.routes.is_empty()
            || self.route_contract_digests.len() != self.routes.len()
            || self
                .routes
                .iter()
                .any(|r| r.trim().is_empty() || r.len() > 256)
            || self.exposure.len() > 1024
            || self.outputs.len() > 1024
            || self.outputs.iter().any(|o| {
                o.statement.trim().is_empty()
                    || o.statement.len() > 4096
                    || o.subject
                        .as_ref()
                        .is_some_and(|s| s.trim().is_empty() || s.len() > 160)
                    || o.subject.is_some() != (self.kind == ForeignAuditKind::Ego)
                    || !(matches!(
                        o.status.as_str(),
                        "observed" | "planned" | "requested" | "possible" | "expected"
                    ) || (o.status == "reported"
                        && self.kind == ForeignAuditKind::Ego
                        && self.capture.scope == ForeignOwnerScope::User
                        && o.time_scope == "unspecified"))
                    || !matches!(
                        o.time_scope.as_str(),
                        "past" | "current" | "future" | "unspecified"
                    )
                    || o.citations.is_empty()
                    || o.citations.len() > 8
            })
        {
            return Err("invalid foreign audit receipt".into());
        }
        let mut frame = b"RELFAUD1".to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        if frame.len() > 4 * 1024 * 1024 {
            return Err("foreign audit receipt exceeds bound".into());
        }
        Ok(frame)
    }
    pub(crate) fn decode(frame: &[u8]) -> Result<Self, String> {
        if !frame.starts_with(b"RELFAUD1") || frame.len() > 4 * 1024 * 1024 {
            return Err("invalid foreign audit marker".into());
        }
        let v: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if v.encode()? != frame {
            return Err("noncanonical foreign audit receipt".into());
        }
        Ok(v)
    }
}

/// Explicit, exact request to terminally retire a foreign source Memory.
/// Unlike native retirement this requires foreign source identity, an owner
/// management grant and source receipt proof, never native direct authority.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ForeignRetirementRequest {
    pub owner: [u8; 16],
    pub memory: MemoryId,
    pub expected_revision: u64,
    pub body: MemoryBodyId,
    pub receipt_digest: [u8; 32],
}

/// Durable pre-tombstone intent. The operator is represented by a hash of
/// its admitted cohort principal, so no raw actor data is added to the witness.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForeignRetirementIntent {
    pub request: ForeignRetirementRequest,
    pub cohort: [u8; 32],
    pub operator_digest: [u8; 32],
}
impl ForeignRetirementIntent {
    pub(crate) fn operator_digest(principal: &str) -> [u8; 32] {
        let mut digest = Sha256::new();
        digest.update(b"reliquary-foreign-terminal-operator-v1");
        digest.update(principal.as_bytes());
        digest.finalize().into()
    }
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        let mut frame = RETIREMENT_MARKER.to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        Ok(frame)
    }
    pub(crate) fn decode(frame: &[u8]) -> Result<Self, String> {
        if !frame.starts_with(RETIREMENT_MARKER) || frame.len() > 4096 {
            return Err("invalid foreign retirement intent".into());
        }
        let result: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if result.encode()? != frame {
            return Err("noncanonical foreign retirement intent".into());
        }
        Ok(result)
    }
}

/// Minimal immutable birth witness after explicit terminal source erasure.
/// Source actor IDs, original labels, timestamps, raw evidence, spans and
/// classifier decisions are absent. The maintenance manifest must separately
/// validate the tombstone, removed body and normalized physical prefix.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForeignRedactedReceipt {
    pub owner: [u8; 16],
    pub cohort: [u8; 32],
    pub memory: MemoryId,
    pub body: MemoryBodyId,
    pub source_fingerprint: [u8; 32],
    pub receipt_digest: [u8; 32],
}

impl ForeignRedactedReceipt {
    pub(crate) fn from_receipt(frame: &ForeignReceiptFrame) -> Result<Self, String> {
        Ok(Self {
            owner: frame.receipt.owner(),
            cohort: frame.cohort,
            memory: frame.receipt.memory_id(),
            body: frame.receipt.body_id(),
            source_fingerprint: frame.receipt.source_fingerprint()?,
            receipt_digest: frame.receipt.digest()?,
        })
    }
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        if self.source_fingerprint == [0; 32] || self.receipt_digest == [0; 32] {
            return Err("invalid erased foreign receipt digest".into());
        }
        let mut frame = REDACTED_RECEIPT_MARKER.to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        Ok(frame)
    }
    pub(crate) fn decode(frame: &[u8]) -> Result<Self, String> {
        if !frame.starts_with(REDACTED_RECEIPT_MARKER) || frame.len() > 4096 {
            return Err("invalid erased foreign receipt frame".into());
        }
        let result: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if result.encode()? != frame {
            return Err("noncanonical erased foreign receipt".into());
        }
        Ok(result)
    }
    pub(crate) fn verifies_birth(&self, record: &MemoryRecord, scope: ForeignOwnerScope) -> bool {
        let hex =
            |bytes: &[u8]| -> String { bytes.iter().map(|byte| format!("{byte:02x}")).collect() };
        let source = MemorySourceRef {
            owner_id: hex(&self.owner),
            principal_id: None,
            source_episode_id: [0; 32],
            source_node_id: format!("foreign-receipt:{}", hex(&self.receipt_digest)),
            content_source_conversation_id: None,
            content_source_node_id: None,
            grounding_source_conversation_id: None,
            grounding_source_node_id: None,
        };
        record.id == self.memory
            && record.revision == 1
            && record.body_id == self.body
            && record.authority_kind == FOREIGN_AUTHORITY_KIND
            && record.mutation_id.starts_with("foreign-memory:")
            && record.scope
                == match scope {
                    ForeignOwnerScope::Project => "project",
                    ForeignOwnerScope::User => "user",
                }
            && record.lifecycle_state == "extracted"
            && !record.archived
            && record.source_episode_id.is_none()
            && record.parent_id.is_none()
            && record.superseded_by.is_none()
            && record.source_time_ns.is_none()
            && record.temporal_inference.is_none()
            && record.source_ref.as_ref() == Some(&source)
            && record.source_node_id.as_deref() == Some(&source.source_node_id)
    }
}

/// Canonicalize only explicitly pruned foreign Memory bodies. Validation of
/// source owner, tombstones and all references occurs before rewriting.
pub(crate) fn redact_foreign_receipt_for_bodies(
    payload: &[u8],
    bodies: &std::collections::BTreeSet<MemoryBodyId>,
) -> Result<Option<Vec<u8>>, String> {
    if payload.starts_with(RECEIPT_MARKER) {
        let source = ForeignReceiptFrame::decode(payload)?;
        return if bodies.contains(&source.receipt.body_id()) {
            Ok(Some(
                ForeignRedactedReceipt::from_receipt(&source)?.encode()?,
            ))
        } else {
            Ok(None)
        };
    }
    if payload.starts_with(REDACTED_RECEIPT_MARKER) {
        let witness = ForeignRedactedReceipt::decode(payload)?;
        if !bodies.contains(&witness.body) {
            return Err("redacted foreign receipt has no selected terminal body".into());
        }
        return Ok(Some(witness.encode()?));
    }
    Ok(None)
}

/// Owner-local foreign REL Freshness birth; immutable receipt and cut only.
/// The body, labels and source actor are never repeated in this stage proof.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForeignFreshnessBirth {
    pub owner: [u8; 16],
    pub cohort: [u8; 32],
    pub memory: MemoryId,
    pub receipt_digest: [u8; 32],
    pub archive_version: u64,
    pub rel_turn: u64,
}

impl ForeignFreshnessBirth {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, String> {
        let mut frame = FRESHNESS_BIRTH_MARKER.to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| e.to_string())?);
        Ok(frame)
    }
    pub(crate) fn decode(frame: &[u8]) -> Result<Self, String> {
        if !frame.starts_with(FRESHNESS_BIRTH_MARKER) || frame.len() > 4096 {
            return Err("invalid foreign Freshness baseline record".into());
        }
        let result: Self = serde_json::from_slice(&frame[8..]).map_err(|e| e.to_string())?;
        if result.encode()? != frame {
            return Err("noncanonical foreign Freshness baseline".into());
        }
        Ok(result)
    }
}

/// Counts are based on actual owner-local receipt and birth evidence only.
/// Future workers must publish their own exact stage proofs before marking
/// embeddings, entity, Dream, Perception, Ego or Identity complete.
#[derive(Debug, Clone, Eq, PartialEq, Serialize)]
pub struct ForeignCohortStatus {
    pub id: [u8; 32],
    pub activity_cut: ForeignActivityCut,
    pub members: usize,
    pub pending_classification_or_receipt: usize,
    pub receipt_pending_birth: usize,
    pub admitted_births: usize,
    /// REL baseline enrollment only; this is not Dream admission/completion.
    pub freshness_births: usize,
    pub downstream_processing_implemented: bool,
}

/// Embedding completion is derived from the active destination compatibility
/// profile and its exact retained body mappings, never source vector metadata.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct ForeignCohortVectorStatus {
    pub cohort: [u8; 32],
    pub profile: [u8; 32],
    pub unadmitted: usize,
    pub excluded_terminal_or_archived: usize,
    pub ready: usize,
    pub missing: usize,
}

#[cfg(test)]
mod tests {
    use super::*;
    fn receipt(
        operator: &str,
        owner: [u8; 16],
        scope: ForeignOwnerScope,
    ) -> Result<ForeignMemoryReceipt, String> {
        ForeignMemoryReceipt::prepare(
            owner,
            operator,
            ForeignSourceIdentity {
                system: "mem0".into(),
                namespace: "fixture".into(),
                record_id: "record-1".into(),
            },
            scope,
            r#"{"id":"record-1","namespace":"fixture","role":"assistant","user_id":"u"}"#.into(),
            "Foreign statement",
            Vec::new(),
            Vec::new(),
            Some("preference".into()),
            None,
            None,
            1,
            1,
        )
    }

    #[test]
    fn exact_foreign_receipt_has_owner_stable_not_operator_stable_authority() {
        let a = receipt("first-operator", [1; 16], ForeignOwnerScope::User).unwrap();
        let b = receipt("second-operator", [1; 16], ForeignOwnerScope::User).unwrap();
        let c = receipt("first-operator", [2; 16], ForeignOwnerScope::User).unwrap();
        assert_eq!(a.memory_id(), b.memory_id());
        assert_ne!(a.digest().unwrap(), b.digest().unwrap());
        assert_ne!(a.memory_id(), c.memory_id());
        assert_eq!(a.authority, ForeignAuthority::Unknown);
        assert!(a.matches_body("", "Foreign statement"));
        assert!(!a.matches_body("", "Changed statement"));
        assert_eq!(
            ForeignMemoryReceipt::decode(&a.encode().unwrap()).unwrap(),
            a
        );
        assert!(receipt("first-operator", [1; 16], ForeignOwnerScope::Project).is_err());
        let mut invalid = a.clone();
        invalid.source_evidence_json =
            r#"{"metadata":{"nested":{"embedding":[1]}},"id":"record-1","namespace":"fixture","user_id":"u"}"#.into();
        assert!(invalid.encode().is_err());
    }
}
