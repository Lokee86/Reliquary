//! Source-linked Entity decisions and physical publication proof for foreign Memory.
use super::*;
use crate::records::foreign_memory::{
    ForeignEntityCoverageRequest, ForeignEntityDecisionProof, ForeignEntityMapping,
    ForeignEntityRequest, ForeignEntityStageStatus,
};
use sha2::{Digest, Sha256};

const MARKER: &[u8; 8] = b"RELFEIN1";
const COVERAGE_MARKER: &[u8; 8] = b"RELFECO1";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Intent {
    cohort: [u8; 32],
    receipt_digest: [u8; 32],
    source_key: Option<[u8; 32]>,
    proof: ForeignEntityDecisionProof,
    surface_digest: [u8; 32],
    // Surface is reconstructed from the exact body; do not duplicate it here.
    command: EntityMentionCommit,
}
impl Intent {
    fn encode(&self) -> Result<Vec<u8>, OwnerSessionError> {
        if !self.command.surface.is_empty() {
            return Err(invalid("foreign Entity intent duplicates source surface"));
        }
        let mut frame = MARKER.to_vec();
        frame.extend(serde_json::to_vec(self).map_err(|e| invalid(e.to_string()))?);
        if frame.len() > 32 * 1024 {
            return Err(invalid("foreign Entity intent exceeds bound"));
        }
        Ok(frame)
    }
    fn decode(frame: &[u8]) -> Result<Self, OwnerSessionError> {
        if !frame.starts_with(MARKER) || frame.len() > 32 * 1024 {
            return Err(invalid("invalid foreign Entity intent marker"));
        }
        let result: Self =
            serde_json::from_slice(&frame[8..]).map_err(|e| invalid(e.to_string()))?;
        if result.encode()? != frame {
            return Err(invalid("noncanonical foreign Entity intent"));
        }
        Ok(result)
    }
    fn reconstruct(
        &self,
        memories: &MemoryStore,
    ) -> Result<EntityMentionCommit, OwnerSessionError> {
        let mut command = self.command.clone();
        let (record, body) = memories.revision_projection(
            MemoryId(command.key.memory_id),
            Some(command.memory_revision),
        )?;
        let body = body.ok_or_else(|| invalid("foreign Entity exact body is absent"))?;
        if record.body_id != command.body_id
            || record.authority_kind != FOREIGN_AUTHORITY_KIND
            || command.key.field != MemoryTextField::Content
        {
            return Err(invalid("foreign Entity intent source changed"));
        }
        let surface = body
            .content
            .get(command.key.start_byte as usize..command.key.end_byte as usize)
            .ok_or_else(|| invalid("foreign Entity span is invalid"))?;
        if surface.trim().is_empty()
            || <[u8; 32]>::from(Sha256::digest(surface.as_bytes())) != self.surface_digest
        {
            return Err(invalid("foreign Entity source surface differs"));
        }
        command.surface = surface.into();
        Ok(command)
    }
}

#[derive(Default, Serialize, Deserialize)]
pub(super) struct ForeignEntityHistory {
    intents: BTreeMap<MemoryEntityMentionKey, Intent>,
    #[serde(default)]
    coverage: BTreeMap<MemoryId, ForeignEntityCoverageRequest>,
    completed: BTreeMap<MemoryEntityMentionKey, MemoryEntityResolution>,
    source_mappings: BTreeMap<[u8; 32], EntityId>,
}

impl ForeignMemoryHistory {
    fn encode_entity_coverage(
        value: &ForeignEntityCoverageRequest,
    ) -> Result<Vec<u8>, OwnerSessionError> {
        let mut frame = COVERAGE_MARKER.to_vec();
        frame.extend(serde_json::to_vec(value).map_err(|e| invalid(e.to_string()))?);
        if frame.len() > 64 * 1024 {
            return Err(invalid("foreign Entity coverage exceeds bound"));
        }
        Ok(frame)
    }
    fn validate_entity_coverage(
        &self,
        value: &ForeignEntityCoverageRequest,
        memories: &MemoryStore,
    ) -> Result<(), OwnerSessionError> {
        let receipt = self
            .receipts
            .get(&value.memory)
            .ok_or_else(|| invalid("foreign Entity coverage lacks receipt"))?;
        let cohort = self
            .cohorts
            .get(&value.cohort)
            .ok_or_else(|| invalid("foreign Entity coverage lacks cohort"))?;
        if !self.births.contains(&value.memory)
            || self.retired.contains(&value.memory)
            || !cohort.contains(receipt).map_err(invalid)?
            || value.body != receipt.body_id()
            || value.receipt_digest != receipt.digest().map_err(invalid)?
            || value.model.trim().is_empty()
            || value.model.len() > 256
            || value.known.len() > 128
            || value.discovered.len() > 128
            || value.overlapping_additions > 128
            || value.overlapping_additions != value.overlapping.len()
        {
            return Err(invalid("foreign Entity coverage source or bound mismatch"));
        }
        let (_, body) = memories.revision_projection(value.memory, Some(1))?;
        let body = body.ok_or_else(|| invalid("foreign Entity coverage body absent"))?;
        let exact = receipt
            .entity_evidence()
            .iter()
            .filter_map(|e| {
                e.span.map(|[start_byte, end_byte]| MemoryEntityMentionKey {
                    memory_id: value.memory.0,
                    field: MemoryTextField::Content,
                    start_byte,
                    end_byte,
                })
            })
            .collect::<BTreeSet<_>>();
        if value.known.iter().copied().ne(exact)
            || value.discovered.windows(2).any(|w| w[0] >= w[1])
        {
            return Err(invalid(
                "foreign coverage known anchors differ or discovered set is not canonical",
            ));
        }
        if value.overlapping.windows(2).any(|w| w[0] >= w[1]) {
            return Err(invalid("foreign overlap anchors are not canonical"));
        }
        for key in &value.overlapping {
            if key.memory_id != value.memory.0
                || key.field != MemoryTextField::Content
                || body
                    .content
                    .get(key.start_byte as usize..key.end_byte as usize)
                    .is_none_or(|text| text.trim().is_empty())
                || !value
                    .known
                    .iter()
                    .any(|known| known.start_byte < key.end_byte && key.start_byte < known.end_byte)
            {
                return Err(invalid(
                    "foreign ambiguity anchor does not overlap known exact evidence",
                ));
            }
        }
        for key in &value.discovered {
            if key.memory_id != value.memory.0
                || key.field != MemoryTextField::Content
                || body
                    .content
                    .get(key.start_byte as usize..key.end_byte as usize)
                    .is_none_or(|text| text.trim().is_empty())
                || value
                    .known
                    .iter()
                    .any(|known| known.start_byte < key.end_byte && key.start_byte < known.end_byte)
            {
                return Err(invalid(
                    "foreign Entity coverage discovered anchor is not exact new evidence",
                ));
            }
        }
        if self.entities.intents.keys().any(|key| {
            key.memory_id == value.memory.0
                && !value.known.contains(key)
                && !value.discovered.contains(key)
        }) {
            return Err(invalid(
                "foreign coverage omitted an already admitted mention",
            ));
        }
        Ok(())
    }
    pub(super) fn replay_entity_coverage(
        &mut self,
        frame: &[u8],
        memories: &MemoryStore,
    ) -> Result<(), OwnerSessionError> {
        if !frame.starts_with(COVERAGE_MARKER) || frame.len() > 64 * 1024 {
            return Err(invalid("invalid foreign coverage frame"));
        }
        let value: ForeignEntityCoverageRequest =
            serde_json::from_slice(&frame[8..]).map_err(|e| invalid(e.to_string()))?;
        if Self::encode_entity_coverage(&value)? != frame {
            return Err(invalid("noncanonical foreign coverage frame"));
        }
        self.validate_entity_coverage(&value, memories)?;
        if self.entities.coverage.insert(value.memory, value).is_some() {
            return Err(invalid("duplicate foreign Entity coverage"));
        }
        Ok(())
    }
    fn commit_entity_coverage(
        &mut self,
        container: &mut Container,
        memories: &MemoryStore,
        principal: &str,
        value: ForeignEntityCoverageRequest,
    ) -> Result<bool, OwnerSessionError> {
        self.validate_entity_coverage(&value, memories)?;
        let cohort = self
            .cohorts
            .get(&value.cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if cohort.principal() != principal
            || cohort.owner() != container.owner_id()
            || !self.enabled
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        if let Some(existing) = self.entities.coverage.get(&value.memory) {
            return if existing == &value {
                Ok(false)
            } else {
                Err(OwnerSessionError::ManagementConflict)
            };
        }
        container.append(&Self::encode_entity_coverage(&value)?)?;
        container.sync()?;
        self.entities.coverage.insert(value.memory, value);
        Ok(true)
    }
    pub(in crate::session) fn foreign_entity_stage_status(
        &self,
        cohort: [u8; 32],
    ) -> Result<ForeignEntityStageStatus, OwnerSessionError> {
        let source = self
            .cohorts
            .get(&cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let mut status = ForeignEntityStageStatus {
            cohort,
            unadmitted: 0,
            pending_coverage: 0,
            pending_resolution: 0,
            held_ambiguity: 0,
            complete: 0,
        };
        for id in source.member_ids() {
            if !self.births.contains(&id) {
                status.unadmitted += 1;
            } else if let Some(value) = self.entities.coverage.get(&id) {
                if value.overlapping_additions > 0
                    || value.known.iter().chain(&value.discovered).any(|key| {
                        self.entities.completed.get(key).is_some_and(|decision| {
                            matches!(
                                decision.status,
                                MemoryEntityResolutionStatus::Ambiguous { .. }
                            )
                        })
                    })
                {
                    status.held_ambiguity += 1;
                } else if value
                    .known
                    .iter()
                    .chain(&value.discovered)
                    .any(|key| !self.entities.completed.contains_key(key))
                {
                    status.pending_resolution += 1;
                } else {
                    status.complete += 1;
                }
            } else {
                status.pending_coverage += 1;
            }
        }
        Ok(status)
    }
    pub(in crate::session) fn foreign_entity_coverage(
        &self,
        id: MemoryId,
    ) -> Option<&ForeignEntityCoverageRequest> {
        self.entities.coverage.get(&id)
    }
    pub(in crate::session) fn foreign_entity_ready(&self, id: MemoryId) -> bool {
        self.entities.coverage.get(&id).is_some_and(|value| {
            value.overlapping_additions == 0
                && value.known.iter().chain(&value.discovered).all(|key| {
                    self.entities.completed.get(key).is_some_and(|d| {
                        !matches!(d.status, MemoryEntityResolutionStatus::Ambiguous { .. })
                    })
                })
        })
    }
    fn entity_source_key(
        receipt: &ForeignMemoryReceipt,
        command: &EntityMentionCommit,
        source_entity_id: Option<&str>,
    ) -> Result<Option<[u8; 32]>, OwnerSessionError> {
        let span = [command.key.start_byte, command.key.end_byte];
        let anchors = receipt
            .entity_evidence()
            .iter()
            .filter(|e| e.span == Some(span))
            .collect::<Vec<_>>();
        match source_entity_id {
            Some(id) => Ok(Some(
                receipt.verified_entity_key(id, span).map_err(invalid)?,
            )),
            None if anchors.len() == 1 => Err(invalid(
                "exact foreign source link must reuse its source identity",
            )),
            None => Ok(None), // Missing or ambiguous source inventory; no invented source ID.
        }
    }
    fn validate_entity_intent(
        &self,
        intent: &Intent,
        memories: &MemoryStore,
        perception: &PerceptionStore,
    ) -> Result<EntityMentionCommit, OwnerSessionError> {
        let command = intent.reconstruct(memories)?;
        let id = MemoryId(command.key.memory_id);
        let receipt = self
            .receipts
            .get(&id)
            .ok_or_else(|| invalid("foreign Entity lacks source receipt"))?;
        let cohort = self
            .cohorts
            .get(&intent.cohort)
            .ok_or_else(|| invalid("foreign Entity lacks cohort"))?;
        if !self.births.contains(&id)
            || self.retired.contains(&id)
            || !cohort.contains(receipt).map_err(invalid)?
            || intent.receipt_digest != receipt.digest().map_err(invalid)?
            || command.owner_id != receipt.owner()
            || command.body_id != receipt.body_id()
            || command.memory_revision != 1
            || command.expected_revision != 0
        {
            return Err(invalid("foreign Entity intent source fence mismatched"));
        }
        let span = [command.key.start_byte, command.key.end_byte];
        let matching = receipt
            .entity_evidence()
            .iter()
            .filter(|e| e.span == Some(span))
            .collect::<Vec<_>>();
        let exact = if matching.len() == 1 {
            Some(
                receipt
                    .verified_entity_key(&matching[0].entity_id, span)
                    .map_err(invalid)?,
            )
        } else {
            None
        };
        if intent.source_key.is_none()
            && !self.entities.coverage.get(&id).is_some_and(|coverage| {
                coverage.known.contains(&command.key) || coverage.discovered.contains(&command.key)
            })
        {
            return Err(invalid(
                "missing foreign Entity mention lacks prior exact coverage",
            ));
        }
        if exact != intent.source_key {
            return Err(invalid("foreign Entity source link identity changed"));
        }
        let mapped = intent
            .source_key
            .and_then(|key| self.entities.source_mappings.get(&key));
        match (&intent.proof, mapped) {
            (ForeignEntityDecisionProof::ReusedSourceId, Some(target)) => {
                if command.status
                    != (MemoryEntityResolutionStatus::Resolved {
                        entity_id: *target,
                        reason: EntityResolutionReason::ContextMatch,
                    })
                    || command.new_entity.is_some()
                    || command.target_revisions.len() != 1
                    || command.target_revisions[0].0 != *target
                {
                    return Err(invalid(
                        "foreign Entity reuse did not retain the accepted source-ID mapping",
                    ));
                }
            }
            (ForeignEntityDecisionProof::Evaluated { model, .. }, None)
                if !model.trim().is_empty() && model.len() <= 256 => {}
            _ => {
                return Err(invalid(
                    "foreign Entity decision proof does not match prior source-ID mapping",
                ));
            }
        }
        for &(entity, revision) in &command.target_revisions {
            if perception
                .entity_revision(entity, revision)
                .is_none_or(|row| row.kind == reliquary_perception_store::PRINCIPAL_ENTITY_KIND)
            {
                return Err(invalid(
                    "foreign Entity cannot select unavailable or principal Entity",
                ));
            }
        }
        Ok(command)
    }
    pub(super) fn replay_entity_intent(
        &mut self,
        frame: &[u8],
        memories: &MemoryStore,
        perception: &PerceptionStore,
    ) -> Result<(), OwnerSessionError> {
        let intent = Intent::decode(frame)?;
        self.validate_entity_intent(&intent, memories, perception)?;
        if self
            .entities
            .intents
            .insert(intent.command.key, intent)
            .is_some()
        {
            return Err(invalid("duplicate foreign Entity intent"));
        }
        Ok(())
    }
    pub(super) fn accept_entity_resolution(
        &mut self,
        value: MemoryEntityResolution,
        memories: &MemoryStore,
        perception: &PerceptionStore,
    ) -> Result<(), OwnerSessionError> {
        let intent = self
            .entities
            .intents
            .get(&value.key)
            .ok_or_else(|| invalid("foreign Entity resolution lacks prior source proof"))?;
        let command = intent.reconstruct(memories)?;
        if value.revision != command.expected_revision + 1
            || value.updated_at_ns != command.updated_at_ns
            || self.entities.completed.contains_key(&value.key)
        {
            return Err(invalid(
                "foreign Entity resolution retries differ from intent",
            ));
        }
        if let Some((kind, summary)) = &command.new_entity {
            let MemoryEntityResolutionStatus::Resolved { entity_id, reason } = value.status else {
                return Err(invalid("foreign Entity creation did not resolve"));
            };
            let MemoryEntityResolutionStatus::Unresolved { reason: planned } = command.status
            else {
                return Err(invalid("invalid foreign Entity intent creation"));
            };
            let entity = perception
                .entity_revision(entity_id, 1)
                .ok_or_else(|| invalid("foreign Entity creation missing"))?;
            if reason != planned
                || entity.kind != *kind
                || entity.summary != *summary
                || entity.canonical_name != command.surface
                || entity.mutation_id
                    != super::super::entity_mention::entity_mention_mutation(value.key, true)
            {
                return Err(invalid("foreign Entity birth differs from source proof"));
            }
        } else if value.status != command.status {
            return Err(invalid("foreign Entity result differs from source proof"));
        }
        if let (Some(key), MemoryEntityResolutionStatus::Resolved { entity_id, .. }) =
            (intent.source_key, &value.status)
        {
            if self
                .entities
                .source_mappings
                .get(&key)
                .is_some_and(|prior| prior != entity_id)
            {
                return Err(invalid("foreign source entity mapped to two destinations"));
            }
            self.entities.source_mappings.insert(key, *entity_id);
        }
        self.entities.completed.insert(value.key, value);
        Ok(())
    }
    pub(in crate::session) fn has_foreign_entity_evidence(&self, memory: MemoryId) -> bool {
        self.entities.coverage.contains_key(&memory)
            || self
                .entities
                .intents
                .keys()
                .any(|key| key.memory_id == memory.0)
    }
    pub(in crate::session) fn foreign_entity_mapping(
        &self,
        receipt: &ForeignMemoryReceipt,
        source_id: &str,
        span: [u32; 2],
        perception: &PerceptionStore,
    ) -> Result<Option<ForeignEntityMapping>, OwnerSessionError> {
        let key = receipt
            .verified_entity_key(source_id, span)
            .map_err(invalid)?;
        let Some(&entity_id) = self.entities.source_mappings.get(&key) else {
            return Ok(None);
        };
        let row = perception
            .entity(entity_id)
            .ok_or(OwnerSessionError::ManagementStale)?;
        if row.kind == reliquary_perception_store::PRINCIPAL_ENTITY_KIND {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        Ok(Some(ForeignEntityMapping {
            source_key: key,
            entity_id,
            entity_revision: row.revision,
        }))
    }
    pub(in crate::session) fn foreign_entity_resume(
        &self,
        key: MemoryEntityMentionKey,
        cohort: [u8; 32],
        source_entity_id: Option<String>,
        memories: &MemoryStore,
    ) -> Result<Option<ForeignEntityRequest>, OwnerSessionError> {
        let Some(intent) = self.entities.intents.get(&key) else {
            return Ok(None);
        };
        let command = intent.reconstruct(memories)?;
        let receipt = self
            .receipts
            .get(&MemoryId(key.memory_id))
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if intent.cohort != cohort
            || Self::entity_source_key(receipt, &command, source_entity_id.as_deref())?
                != intent.source_key
        {
            return Err(OwnerSessionError::ManagementConflict);
        }
        Ok(Some(ForeignEntityRequest {
            cohort,
            source_entity_id,
            proof: intent.proof.clone(),
            command,
        }))
    }
    fn prepare_entity_intent(
        &mut self,
        container: &mut Container,
        memories: &MemoryStore,
        perception: &PerceptionStore,
        principal: &str,
        request: ForeignEntityRequest,
    ) -> Result<EntityMentionCommit, OwnerSessionError> {
        let id = MemoryId(request.command.key.memory_id);
        let receipt = self
            .receipts
            .get(&id)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let cohort = self
            .cohorts
            .get(&request.cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if principal != cohort.principal() || container.owner_id() != request.command.owner_id {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        if let Some(intent) = self.entities.intents.get(&request.command.key) {
            // A retry resumes the admitted command, not a fresh model result.
            if intent.cohort != request.cohort {
                return Err(OwnerSessionError::ManagementConflict);
            }
            return intent.reconstruct(memories);
        }
        let source_key = Self::entity_source_key(
            receipt,
            &request.command,
            request.source_entity_id.as_deref(),
        )?;
        let mut intent = Intent {
            cohort: request.cohort,
            receipt_digest: receipt.digest().map_err(invalid)?,
            source_key,
            proof: request.proof,
            surface_digest: Sha256::digest(request.command.surface.as_bytes()).into(),
            command: request.command,
        };
        intent.command.surface.clear();
        let command = self.validate_entity_intent(&intent, memories, perception)?;
        // Reject stale target revisions before creating a durable intent.
        if command.target_revisions.iter().any(|(id, revision)| {
            perception
                .entity(*id)
                .is_none_or(|entity| entity.revision != *revision)
        }) || perception.mention(command.key).is_some()
        {
            return Err(OwnerSessionError::ManagementStale);
        }
        if let Some((kind, summary)) = &command.new_entity {
            if kind.trim().is_empty()
                || kind == "unknown"
                || kind == reliquary_perception_store::PRINCIPAL_ENTITY_KIND
                || summary.len() > 1024
                || !matches!(
                    command.status,
                    MemoryEntityResolutionStatus::Unresolved { .. }
                )
                || !command.target_revisions.is_empty()
            {
                return Err(invalid("invalid foreign Entity creation proposal"));
            }
            let normalize = |value: &str| {
                value
                    .chars()
                    .filter(|c| c.is_alphanumeric())
                    .flat_map(char::to_lowercase)
                    .collect::<String>()
            };
            let normalized = normalize(&command.surface);
            if perception.entities().any(|entity| {
                entity.kind != reliquary_perception_store::PRINCIPAL_ENTITY_KIND
                    && std::iter::once(&entity.canonical_name)
                        .chain(&entity.aliases)
                        .any(|name| normalize(name) == normalized)
            }) {
                return Err(OwnerSessionError::ManagementConflict);
            }
        } else {
            let targets = match &command.status {
                MemoryEntityResolutionStatus::Resolved { entity_id, .. } => vec![*entity_id],
                MemoryEntityResolutionStatus::Ambiguous { candidates } => candidates.clone(),
                MemoryEntityResolutionStatus::Unresolved { .. } => Vec::new(),
            };
            if targets
                .iter()
                .copied()
                .ne(command.target_revisions.iter().map(|target| target.0))
            {
                return Err(invalid(
                    "foreign Entity targets differ from evaluated result",
                ));
            }
        }
        container.append(&intent.encode()?)?;
        container.sync()?;
        self.entities.intents.insert(command.key, intent);
        Ok(command)
    }
}

impl CommonState {
    fn commit_foreign_entity(
        &mut self,
        container: &mut Container,
        principal: &str,
        request: ForeignEntityRequest,
    ) -> Result<MemoryEntityResolution, OwnerSessionError> {
        let key = request.command.key;
        let command = self.foreign_memory.prepare_entity_intent(
            container,
            &self.memories,
            &self.perception,
            principal,
            request,
        )?;
        if let Some(stored) = self.foreign_memory.entities.completed.get(&key) {
            return Ok(stored.clone());
        }
        let value = super::super::entity_mention::commit_foreign(self, container, command)?;
        container.sync()?;
        self.foreign_memory.accept_entity_resolution(
            value.clone(),
            &self.memories,
            &self.perception,
        )?;
        Ok(value)
    }
}

impl RelWriter {
    pub fn commit_foreign_entity_coverage(
        &mut self,
        principal: &str,
        value: ForeignEntityCoverageRequest,
    ) -> Result<bool, OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let result = self.session.common.foreign_memory.commit_entity_coverage(
            &mut self.container,
            &self.session.common.memories,
            principal,
            value,
        );
        if result.is_ok() {
            self.session.writer_lease_proof = self.container.writer_lease_proof();
        } else if before != self.container.writer_lease_proof()
            || matches!(&result, Err(OwnerSessionError::Container(_)))
        {
            self.session.write_poisoned = true;
        }
        result
    }
    pub fn commit_foreign_entity_mention(
        &mut self,
        principal: &str,
        request: ForeignEntityRequest,
    ) -> Result<MemoryEntityResolution, OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let result =
            self.session
                .common
                .commit_foreign_entity(&mut self.container, principal, request);
        if result.is_ok() {
            self.session.writer_lease_proof = self.container.writer_lease_proof();
        } else if before != self.container.writer_lease_proof()
            || matches!(&result, Err(OwnerSessionError::Container(_)))
        {
            self.session.write_poisoned = true;
        }
        result
    }
}
impl PhyWriter {
    pub fn commit_foreign_entity_coverage(
        &mut self,
        principal: &str,
        value: ForeignEntityCoverageRequest,
    ) -> Result<bool, OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let result = self.common.foreign_memory.commit_entity_coverage(
            &mut self.container,
            &self.common.memories,
            principal,
            value,
        );
        if result.is_ok() {
            self.writer_lease_proof = self.container.writer_lease_proof();
        } else if before != self.container.writer_lease_proof()
            || matches!(&result, Err(OwnerSessionError::Container(_)))
        {
            self.poisoned = true;
        }
        result
    }
    pub fn commit_foreign_entity_mention(
        &mut self,
        principal: &str,
        request: ForeignEntityRequest,
    ) -> Result<MemoryEntityResolution, OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let result = self
            .common
            .commit_foreign_entity(&mut self.container, principal, request);
        if result.is_ok() {
            self.writer_lease_proof = self.container.writer_lease_proof();
        } else if before != self.container.writer_lease_proof()
            || matches!(&result, Err(OwnerSessionError::Container(_)))
        {
            self.poisoned = true;
        }
        result
    }
}
