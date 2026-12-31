use super::*;
use crate::records::foreign_memory::{
    COHORT_MARKER, FOREIGN_AUTHORITY_KIND, ForeignActivityCut, ForeignCohortReceipt,
    ForeignCohortStatus, ForeignCohortVectorStatus, ForeignFreshnessBirth, ForeignMemoryReceipt,
    ForeignOwnerScope, ForeignReceiptFrame, ForeignRedactedReceipt, ForeignRetirementIntent,
    ForeignRetirementRequest, RECEIPT_MARKER, REDACTED_RECEIPT_MARKER,
};
use serde::{Deserialize, Serialize};
use std::io::Read;
#[path = "foreign_memory_entity.rs"]
mod entity;
use entity::ForeignEntityHistory;
#[path = "foreign_memory_dream.rs"]
mod dream;
use dream::ForeignDreamHistory;
#[path = "foreign_memory_audit.rs"]
mod audit;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct ForeignMemoryHistory {
    #[serde(default)]
    pub(super) enabled: bool,
    receipts: BTreeMap<MemoryId, ForeignMemoryReceipt>,
    #[serde(default)]
    entities: ForeignEntityHistory,
    #[serde(default)]
    dreams: ForeignDreamHistory,
    #[serde(default)]
    audits: BTreeMap<
        ([u8; 32], crate::records::foreign_memory::ForeignAuditKind),
        crate::records::foreign_memory::ForeignAuditReceipt,
    >,
    #[serde(default)]
    redacted: BTreeMap<MemoryId, ForeignRedactedReceipt>,
    #[serde(default)]
    retirement_intents: BTreeMap<MemoryId, ForeignRetirementIntent>,
    #[serde(default)]
    retired: BTreeSet<MemoryId>,
    #[serde(default)]
    receipt_cohorts: BTreeMap<MemoryId, [u8; 32]>,
    #[serde(default)]
    freshness_births: BTreeMap<MemoryId, ForeignFreshnessBirth>,
    cohorts: BTreeMap<[u8; 32], ForeignCohortReceipt>,
    #[serde(default)]
    member_cohorts: BTreeMap<MemoryId, [u8; 32]>,
    births: BTreeSet<MemoryId>,
}

fn invalid(reason: impl Into<String>) -> OwnerSessionError {
    OwnerSessionError::Record(reason.into())
}

fn matches_frame(prefix: &[u8]) -> bool {
    let body = reliquary_container::decode_publication(prefix)
        .ok()
        .flatten()
        .map_or(prefix, |envelope| envelope.body);
    body.starts_with(b"RELFMEM")
        || body.starts_with(b"RELFCOH")
        || body.starts_with(b"RELFFB")
        || body.starts_with(b"RELFMRT")
        || body.starts_with(b"RELFEIN")
        || body.starts_with(b"RELFECO")
        || body.starts_with(b"RELFDIN")
        || body.starts_with(b"RELFDST")
        || body.starts_with(b"RELFAUD")
        || body.starts_with(b"RELPER01")
        || body.starts_with(b"RELMTMB1")
        || body.starts_with(b"RELMCRT1")
        || body.starts_with(b"RELDRB01")
}

fn receipt_frame(prefix: &[u8]) -> bool {
    let body = reliquary_container::decode_publication(prefix)
        .ok()
        .flatten()
        .map_or(prefix, |e| e.body);
    body.starts_with(b"RELFMEM")
        || body.starts_with(b"RELFCOH")
        || body.starts_with(b"RELFFB")
        || body.starts_with(b"RELFMRT")
        || body.starts_with(b"RELFEIN")
        || body.starts_with(b"RELFECO")
        || body.starts_with(b"RELFDIN")
        || body.starts_with(b"RELFDST")
        || body.starts_with(b"RELFAUD")
}

impl ForeignMemoryHistory {
    fn check_cohort_membership_conflicts(
        &self,
        cohort: &ForeignCohortReceipt,
    ) -> Result<(), OwnerSessionError> {
        for id in cohort.member_ids() {
            if let Some(existing_id) = self.member_cohorts.get(&id) {
                if *existing_id != cohort.id() {
                    return Err(OwnerSessionError::ManagementConflict);
                }
                let existing = self
                    .cohorts
                    .get(existing_id)
                    .ok_or(OwnerSessionError::ManagementEvidence)?;
                if existing.principal() != cohort.principal()
                    || existing.member_fingerprint(id) != cohort.member_fingerprint(id)
                {
                    return Err(OwnerSessionError::ManagementConflict);
                }
            }
        }
        Ok(())
    }
    fn insert_cohort(&mut self, cohort: ForeignCohortReceipt) -> Result<(), OwnerSessionError> {
        self.check_cohort_membership_conflicts(&cohort)?;
        if self.cohorts.contains_key(&cohort.id()) {
            return Err(invalid("duplicate physical foreign cohort"));
        }
        for id in cohort.member_ids() {
            self.member_cohorts.insert(id, cohort.id());
        }
        self.cohorts.insert(cohort.id(), cohort);
        Ok(())
    }
    pub(in crate::session) fn member_cohort(&self, id: MemoryId) -> Option<&ForeignCohortReceipt> {
        self.member_cohorts
            .get(&id)
            .and_then(|c| self.cohorts.get(c))
    }
    fn validate_owner(
        container: &Container,
        receipt: &ForeignMemoryReceipt,
    ) -> Result<(), OwnerSessionError> {
        if container.version() != reliquary_container::FOREIGN_2_3
            || receipt.owner() != container.owner_id()
            || (receipt.scope() == ForeignOwnerScope::Project)
                != (container.identity().file_kind == FileKind::Reliquary)
        {
            return Err(invalid("foreign receipt requires matching upgraded owner"));
        }
        Ok(())
    }

    pub(super) fn open(
        container: &Container,
        memories: &MemoryStore,
        dreams: &DreamEvidenceStore,
        perception: &PerceptionStore,
        graph: &GraphStore,
        foreign_dream_cuts: &BTreeMap<u64, (u64, u64)>,
        archive_cuts: Option<&BTreeMap<u64, (u64, u64)>>,
        pruned_bodies: &BTreeSet<MemoryBodyId>,
    ) -> Result<Self, OwnerSessionError> {
        // A normal owner cannot contain the new authority family. Avoid a
        // history scan unless the file is foreign-enabled or a foreign birth
        // is actually in its Memory projection.
        let foreign_ids: BTreeSet<_> = memories
            .memory_ids()
            .filter(|id| {
                memories.revision_record(*id, Some(1)).is_ok_and(|r| {
                    r.authority_kind == FOREIGN_AUTHORITY_KIND
                        || r.mutation_id.starts_with("foreign-memory:")
                })
            })
            .collect();
        let mut history = Self {
            enabled: container.version() == reliquary_container::FOREIGN_2_3,
            ..Self::default()
        };
        // Detached replay callers may lack the REL prefix supplied by RelSession.
        // Only migrated RELs need this fallback; no native owner extra scan.
        let fallback = if history.enabled
            && container.identity().file_kind == FileKind::Reliquary
            && archive_cuts.is_none()
        {
            Some(
                super::observations::open_archive(container, false)?
                    .1
                    .grouped_publications,
            )
        } else {
            None
        };
        let archive_cuts = archive_cuts.or(fallback.as_ref());
        let select = if foreign_ids.is_empty() {
            receipt_frame
        } else {
            matches_frame
        };
        let mut frames = container.matching_physical_cursor(select)?;
        while let Some(mut frame) = frames.next_frame()? {
            if frame.object().length > 128 * 1024 * 1024 {
                return Err(invalid("foreign source replay frame exceeds bound"));
            }
            let mut payload = Vec::new();
            frame
                .read_to_end(&mut payload)
                .map_err(ContainerError::from)?;
            let envelope = reliquary_container::decode_publication(&payload)?;
            let body = envelope.as_ref().map_or(payload.as_slice(), |e| e.body);
            if body.starts_with(b"RELFCOH") {
                if envelope.is_some()
                    || !body.starts_with(COHORT_MARKER)
                    || container.version() != reliquary_container::FOREIGN_2_3
                {
                    return Err(invalid("invalid foreign cohort frame"));
                }
                let cohort = ForeignCohortReceipt::decode_frame(body).map_err(invalid)?;
                let offset = frame.object().offset;
                let actual_cut = if container.identity().file_kind == FileKind::Reliquary {
                    let &(archive_version, rel_turn) = archive_cuts
                        .and_then(|cuts| cuts.get(&offset))
                        .ok_or_else(|| invalid("foreign cohort lacks verified Archive prefix"))?;
                    ForeignActivityCut::Rel {
                        archive_version,
                        rel_turn,
                    }
                } else {
                    let &settled_ordinal = dreams
                        .foreign_activity_cuts
                        .get(&offset)
                        .ok_or_else(|| invalid("foreign cohort lacks verified PHY prefix"))?;
                    ForeignActivityCut::Phy { settled_ordinal }
                };
                if cohort.activity_cut() != Some(actual_cut) {
                    return Err(invalid(
                        "foreign cohort activity cut differs from physical prefix",
                    ));
                }
                history.check_cohort_membership_conflicts(&cohort)?;
                for id in cohort.member_ids() {
                    if let Some(existing) = history.receipts.get(&id) {
                        if !cohort.contains(existing).map_err(invalid)? {
                            return Err(invalid("foreign cohort conflicts with retained source"));
                        }
                    }
                }
                if cohort.owner() != container.owner_id()
                    || (cohort.scope() == ForeignOwnerScope::Project)
                        != (container.identity().file_kind == FileKind::Reliquary)
                {
                    return Err(invalid("wrong-owner foreign cohort"));
                }
                history.insert_cohort(cohort)?;
            } else if body.starts_with(REDACTED_RECEIPT_MARKER) {
                if envelope.is_some() || !history.enabled {
                    return Err(invalid("redacted foreign receipt requires upgraded owner"));
                }
                let witness = ForeignRedactedReceipt::decode(body).map_err(invalid)?;
                let cohort = history
                    .cohorts
                    .get(&witness.cohort)
                    .ok_or_else(|| invalid("redacted foreign receipt lacks prior cohort"))?;
                if witness.owner != container.owner_id()
                    || !pruned_bodies.contains(&witness.body)
                    || cohort.member_fingerprint(witness.memory) != Some(witness.source_fingerprint)
                    || history.receipts.contains_key(&witness.memory)
                    || history
                        .receipt_cohorts
                        .insert(witness.memory, witness.cohort)
                        .is_some()
                    || history.redacted.insert(witness.memory, witness).is_some()
                {
                    return Err(invalid(
                        "redacted foreign receipt lacks terminal source manifest",
                    ));
                }
            } else if body.starts_with(b"RELFMEM") {
                if envelope.is_some() || !body.starts_with(RECEIPT_MARKER) {
                    return Err(invalid("invalid foreign receipt frame"));
                }
                let frame = ForeignReceiptFrame::decode(body).map_err(invalid)?;
                let receipt = frame.receipt;
                let memory_id = receipt.memory_id();
                Self::validate_owner(container, &receipt)?;
                let cohort = history
                    .cohorts
                    .get(&frame.cohort)
                    .ok_or_else(|| invalid("foreign receipt lacks prior cohort"))?;
                if !cohort.contains(&receipt).map_err(invalid)?
                    || cohort.principal() != receipt.admitted_by()
                    || history.redacted.contains_key(&memory_id)
                    || history
                        .receipts
                        .insert(receipt.memory_id(), receipt)
                        .is_some()
                {
                    return Err(invalid("foreign receipt conflicts with cohort membership"));
                }
                history.receipt_cohorts.insert(memory_id, frame.cohort);
            } else if body.starts_with(b"RELFFB") {
                if envelope.is_some()
                    || !history.enabled
                    || container.identity().file_kind != FileKind::Reliquary
                {
                    return Err(invalid("foreign Freshness baseline requires upgraded REL"));
                }
                let baseline = ForeignFreshnessBirth::decode(body).map_err(invalid)?;
                let expected = history.expected_freshness_birth(baseline.memory)?;
                if baseline != expected
                    || history
                        .freshness_births
                        .insert(baseline.memory, baseline)
                        .is_some()
                {
                    return Err(invalid(
                        "foreign Freshness baseline conflicts with prior receipt and birth",
                    ));
                }
            } else if body.starts_with(b"RELFAUD") {
                if envelope.is_some() || !history.enabled {
                    return Err(invalid("foreign audit requires upgraded owner"));
                }
                let &(memory_version, graph_version) = foreign_dream_cuts
                    .get(&frame.object().offset)
                    .ok_or_else(|| invalid("foreign audit lacks physical Memory/Graph prefix"))?;
                let receipt = crate::records::foreign_memory::ForeignAuditReceipt::decode(body)
                    .map_err(invalid)?;
                history.replay_audit(receipt, memories, memory_version, graph_version)?;
            } else if body.starts_with(b"RELFDIN") || body.starts_with(b"RELFDST") {
                if envelope.is_some() || !history.enabled {
                    return Err(invalid("foreign Dream frame requires upgraded owner"));
                }
                let offset = frame.object().offset;
                let &(memory_version, graph_version) = foreign_dream_cuts
                    .get(&offset)
                    .ok_or_else(|| invalid("foreign Dream lacks physical Memory/Graph prefix"))?;
                let actual = if container.identity().file_kind == FileKind::Reliquary {
                    let &(archive_version, rel_turn) = archive_cuts
                        .and_then(|cuts| cuts.get(&offset))
                        .ok_or_else(|| invalid("foreign Dream lacks physical Archive prefix"))?;
                    ForeignActivityCut::Rel {
                        archive_version,
                        rel_turn,
                    }
                } else {
                    let &settled_ordinal = dreams
                        .foreign_activity_cuts
                        .get(&offset)
                        .ok_or_else(|| invalid("foreign Dream lacks physical PHY prefix"))?;
                    ForeignActivityCut::Phy { settled_ordinal }
                };
                if body.starts_with(b"RELFDIN") {
                    let begin = crate::records::foreign_memory::ForeignDreamBegin::decode(body)
                        .map_err(invalid)?;
                    if (begin.memory_version, begin.graph_version, begin.activity)
                        != (memory_version, graph_version, actual)
                    {
                        return Err(invalid("foreign Dream begin differs from physical cut"));
                    }
                    history.replay_dream_begin(begin, memories)?;
                } else {
                    let settlement =
                        crate::records::foreign_memory::ForeignDreamSettlement::decode(body)
                            .map_err(invalid)?;
                    if (
                        settlement.memory_version,
                        settlement.graph_version,
                        settlement.activity,
                    ) != (memory_version, graph_version, actual)
                    {
                        return Err(invalid(
                            "foreign Dream settlement differs from physical cut",
                        ));
                    }
                    history.replay_dream_settlement(settlement, memories)?;
                }
            } else if body.starts_with(b"RELFECO") {
                if envelope.is_some() || !history.enabled {
                    return Err(invalid("foreign Entity coverage requires upgraded owner"));
                }
                history.replay_entity_coverage(body, memories)?;
            } else if body.starts_with(b"RELFEIN") {
                if envelope.is_some() || !history.enabled {
                    return Err(invalid("foreign Entity intent requires upgraded owner"));
                }
                history.replay_entity_intent(body, memories, perception)?;
            } else if body.starts_with(b"RELPER01") {
                if let Some((owner, mention)) =
                    reliquary_perception_store::mention_resolution_in_frame(body)?
                    && foreign_ids.contains(&MemoryId(mention.key.memory_id))
                {
                    if owner != container.owner_id() {
                        return Err(invalid("foreign mention owner differs"));
                    }
                    history.accept_entity_resolution(mention, memories, perception)?;
                }
            } else if body.starts_with(b"RELFMRT") {
                if envelope.is_some() || !history.enabled {
                    return Err(invalid("foreign retirement intent requires upgraded owner"));
                }
                let intent = ForeignRetirementIntent::decode(body).map_err(invalid)?;
                let actual = history.expected_retirement_intent(&intent.request)?;
                if intent != actual
                    || history
                        .retirement_intents
                        .insert(intent.request.memory, intent)
                        .is_some()
                {
                    return Err(invalid(
                        "foreign retirement intent conflicts with prior birth",
                    ));
                }
            } else if body.starts_with(b"RELMTMB1") {
                let (memory, version) = reliquary_memory_core::history_change_in_frame(body)?
                    .ok_or_else(|| invalid("missing terminal Memory frame"))?;
                if foreign_ids.contains(&memory) {
                    let intent = history.retirement_intents.get(&memory).ok_or_else(|| {
                        invalid("foreign terminal Memory lacks prior retirement intent")
                    })?;
                    let tombstone = memories
                        .terminal_at_cut(memory, version)
                        .ok_or_else(|| invalid("foreign terminal Memory tombstone missing"))?;
                    if tombstone.revision != intent.request.expected_revision + 1
                        || tombstone.memory_version != version
                        || !history.retired.insert(memory)
                    {
                        return Err(invalid("foreign tombstone differs from retirement intent"));
                    }
                }
            } else if body.starts_with(b"RELDRB01") {
                let batch = crate::records::dream_batch::DreamBatchRecord::decode(body)
                    .map_err(invalid)?
                    .ok_or_else(|| invalid("missing foreign-aware Dream batch"))?;
                let cut = batch.request().map_err(invalid)?;
                validate_dream_authority(memories, &cut)?;
                if cut
                    .observed
                    .first()
                    .is_some_and(|root| foreign_ids.contains(&root.id))
                {
                    history.accept_foreign_dream_batch(&cut, graph)?;
                }
            } else if body.starts_with(b"RELMCRT1") && !foreign_ids.is_empty() {
                let record = reliquary_memory_core::decode_grouped_creation(body)?;
                if foreign_ids.contains(&record.id) {
                    let matches = if let Some(receipt) = history.receipts.get(&record.id) {
                        receipt.verifies_birth(&record).map_err(invalid)?
                    } else if let Some(witness) = history.redacted.get(&record.id) {
                        let scope = history
                            .cohorts
                            .get(&witness.cohort)
                            .ok_or_else(|| invalid("redacted receipt lacks cohort"))?
                            .scope();
                        witness.verifies_birth(&record, scope)
                    } else {
                        return Err(invalid("foreign Memory has no prior receipt"));
                    };
                    if !matches || !history.births.insert(record.id) {
                        return Err(invalid("foreign Memory birth does not match its receipt"));
                    }
                }
            }
        }
        for id in memories.memory_ids() {
            let revisions = memories
                .revision_records_at_cut(id, memories.memory_version())
                .unwrap_or_default();
            if foreign_ids.contains(&id) {
                let (_, body) = memories.revision_projection(id, Some(1))?;
                if let Some(receipt) = history.receipts.get(&id) {
                    let body = body.ok_or_else(|| {
                        invalid("foreign source body absent without redacted receipt")
                    })?;
                    if !receipt.matches_body(&body.title, &body.content) {
                        return Err(invalid("foreign source body differs from its receipt"));
                    }
                    receipt.validate_spans(&body.content).map_err(invalid)?;
                } else if let Some(witness) = history.redacted.get(&id) {
                    if body.is_some()
                        || !pruned_bodies.contains(&witness.body)
                        || memories
                            .terminal_at_cut(id, memories.memory_version())
                            .is_none()
                    {
                        return Err(invalid(
                            "foreign redacted witness lacks terminal body/tombstone proof",
                        ));
                    }
                } else {
                    return Err(invalid("missing foreign birth receipt"));
                }
                if memories
                    .terminal_at_cut(id, memories.memory_version())
                    .is_some()
                    != history.retired.contains(&id)
                {
                    return Err(invalid("foreign terminal state lacks governed retirement"));
                }
                let first = &revisions[0];
                if revisions.iter().any(|r| {
                    r.authority_kind != FOREIGN_AUTHORITY_KIND
                        || r.source_ref != first.source_ref
                        || r.source_node_id != first.source_node_id
                        || r.scope != first.scope
                        || r.source_episode_id.is_some()
                }) {
                    return Err(invalid(
                        "foreign Memory revision cannot acquire native authority",
                    ));
                }
            } else if revisions
                .iter()
                .any(|r| r.authority_kind == FOREIGN_AUTHORITY_KIND)
            {
                return Err(invalid("non-foreign Memory revision has foreign authority"));
            }
        }
        if history
            .redacted
            .keys()
            .any(|id| !history.births.contains(id))
        {
            return Err(invalid("foreign redacted witness has no retained birth"));
        }
        if history.births != foreign_ids {
            return Err(invalid(
                "foreign Memory birth must be standalone and source-receipted",
            ));
        }
        Ok(history)
    }

    pub(super) fn receipt(&self, id: MemoryId) -> Option<&ForeignMemoryReceipt> {
        self.receipts.get(&id)
    }

    fn begin(
        &mut self,
        container: &mut Container,
        principal: &str,
        mut cohort: ForeignCohortReceipt,
        activity_cut: ForeignActivityCut,
    ) -> Result<bool, OwnerSessionError> {
        if !self.enabled
            || cohort.owner() != container.owner_id()
            || principal != cohort.principal()
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        if (cohort.scope() == ForeignOwnerScope::Project)
            != (container.identity().file_kind == FileKind::Reliquary)
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        for id in cohort.member_ids() {
            if let Some(existing) = self.receipts.get(&id) {
                if !cohort.contains(existing).map_err(invalid)? {
                    return Err(OwnerSessionError::ManagementConflict);
                }
            }
        }
        self.check_cohort_membership_conflicts(&cohort)?;
        if self.cohorts.contains_key(&cohort.id()) {
            return Ok(false);
        }
        cohort.bind_activity_cut(activity_cut).map_err(invalid)?;
        container.append(&cohort.encode_frame().map_err(invalid)?)?;
        container.sync()?;
        self.insert_cohort(cohort)?;
        Ok(true)
    }

    pub(super) fn status(&self, id: [u8; 32]) -> Option<ForeignCohortStatus> {
        let cohort = self.cohorts.get(&id)?;
        let members = cohort.member_ids().count();
        let admitted_births = cohort
            .member_ids()
            .filter(|id| self.births.contains(id))
            .count();
        let receipt_pending_birth = cohort
            .member_ids()
            .filter(|id| self.receipts.contains_key(id) && !self.births.contains(id))
            .count();
        Some(ForeignCohortStatus {
            id,
            activity_cut: cohort.activity_cut()?,
            members,
            admitted_births,
            freshness_births: cohort
                .member_ids()
                .filter(|id| self.freshness_births.contains_key(id))
                .count(),
            receipt_pending_birth,
            pending_classification_or_receipt: members - admitted_births - receipt_pending_birth,
            downstream_processing_implemented: false,
        })
    }

    fn expected_freshness_birth(
        &self,
        memory: MemoryId,
    ) -> Result<ForeignFreshnessBirth, OwnerSessionError> {
        if !self.births.contains(&memory) {
            return Err(invalid("foreign Freshness lacks prior Memory birth"));
        }
        let (owner, receipt_digest) = if let Some(receipt) = self.receipts.get(&memory) {
            (receipt.owner(), receipt.digest().map_err(invalid)?)
        } else if let Some(witness) = self.redacted.get(&memory) {
            (witness.owner, witness.receipt_digest)
        } else {
            return Err(invalid("foreign Freshness lacks receipt"));
        };
        let cohort_id = *self
            .receipt_cohorts
            .get(&memory)
            .ok_or_else(|| invalid("foreign Freshness lacks original cohort"))?;
        let cohort = self
            .cohorts
            .get(&cohort_id)
            .ok_or_else(|| invalid("foreign Freshness original cohort missing"))?;
        let Some(ForeignActivityCut::Rel {
            archive_version,
            rel_turn,
        }) = cohort.activity_cut()
        else {
            return Err(invalid(
                "foreign Freshness requires REL activity coordinate",
            ));
        };
        Ok(ForeignFreshnessBirth {
            owner,
            cohort: cohort_id,
            memory,
            receipt_digest,
            archive_version,
            rel_turn,
        })
    }

    /// Replay has already checked this carrier at its exact physical prefix.
    pub(super) fn decode_freshness_birth(
        &self,
        frame: &[u8],
        freshness: &FreshnessStore,
    ) -> Result<Vec<Vec<u8>>, String> {
        let baseline = ForeignFreshnessBirth::decode(frame)?;
        if self.freshness_births.get(&baseline.memory) != Some(&baseline) {
            return Err("foreign Freshness baseline is not owner-admitted".into());
        }
        Ok(vec![freshness.prepare_foreign_birth(
            FreshnessMemoryId(baseline.memory.0),
            baseline.rel_turn,
        )?])
    }

    pub(super) fn verify_freshness_births(
        &self,
        freshness: &FreshnessStore,
    ) -> Result<(), OwnerSessionError> {
        for memory in &self.births {
            if freshness.has_durable_birth(FreshnessMemoryId(memory.0))
                != self.freshness_births.contains_key(memory)
                || freshness.foreign_admitted_coordinate(FreshnessMemoryId(memory.0))
                    != self.expected_foreign_freshness_admission(*memory)
            {
                return Err(invalid(
                    "foreign Freshness enrollment is not receipt-backed",
                ));
            }
        }
        Ok(())
    }

    fn enroll_freshness_birth(
        &mut self,
        container: &mut Container,
        freshness: &mut FreshnessStore,
        memory: MemoryId,
    ) -> Result<(), OwnerSessionError> {
        let expected = self.expected_freshness_birth(memory)?;
        if let Some(existing) = self.freshness_births.get(&memory) {
            if existing != &expected || !freshness.has_durable_birth(FreshnessMemoryId(memory.0)) {
                return Err(invalid(
                    "foreign Freshness retry conflicts with accepted baseline",
                ));
            }
            return Ok(());
        }
        let effect = freshness
            .prepare_foreign_birth(FreshnessMemoryId(memory.0), expected.rel_turn)
            .map_err(invalid)?;
        container.append(&expected.encode().map_err(invalid)?)?;
        container.sync()?;
        freshness.ingest_payload(&effect).map_err(invalid)?;
        self.freshness_births.insert(memory, expected);
        Ok(())
    }

    fn expected_retirement_intent(
        &self,
        request: &ForeignRetirementRequest,
    ) -> Result<ForeignRetirementIntent, OwnerSessionError> {
        // First implemented scope: unlinked original foreign birth. Do not
        // pretend arbitrary derived revisions can be erased by this path.
        if request.expected_revision != 1 || !self.births.contains(&request.memory) {
            return Err(invalid(
                "foreign retirement requires an unlinked original birth",
            ));
        }
        let (owner, body, digest) = if let Some(receipt) = self.receipts.get(&request.memory) {
            (
                receipt.owner(),
                receipt.body_id(),
                receipt.digest().map_err(invalid)?,
            )
        } else if let Some(witness) = self.redacted.get(&request.memory) {
            (witness.owner, witness.body, witness.receipt_digest)
        } else {
            return Err(invalid("foreign retirement lacks source proof"));
        };
        if (owner, body, digest) != (request.owner, request.body, request.receipt_digest) {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        let cohort_id = *self
            .receipt_cohorts
            .get(&request.memory)
            .ok_or_else(|| invalid("foreign retirement lacks cohort"))?;
        let cohort = self
            .cohorts
            .get(&cohort_id)
            .ok_or_else(|| invalid("foreign retirement lacks original cohort"))?;
        Ok(ForeignRetirementIntent {
            request: *request,
            cohort: cohort_id,
            operator_digest: ForeignRetirementIntent::operator_digest(cohort.principal()),
        })
    }

    fn retire(
        &mut self,
        container: &mut Container,
        memories: &mut MemoryStore,
        principal: &str,
        request: ForeignRetirementRequest,
    ) -> Result<TerminalTombstone, OwnerSessionError> {
        let intent = self.expected_retirement_intent(&request)?;
        if intent.operator_digest != ForeignRetirementIntent::operator_digest(principal)
            || !self.enabled
            || container.owner_id() != request.owner
            || self.redacted.contains_key(&request.memory)
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        if let Some(tombstone) = memories.terminal_at_cut(request.memory, memories.memory_version())
        {
            if self.retired.contains(&request.memory)
                && self.retirement_intents.get(&request.memory) == Some(&intent)
            {
                return Ok(tombstone);
            }
            return Err(OwnerSessionError::ManagementConflict);
        }
        let record = memories.revision_record(request.memory, None)?;
        if record.revision != request.expected_revision
            || record.body_id != request.body
            || record.authority_kind != FOREIGN_AUTHORITY_KIND
        {
            return Err(OwnerSessionError::ManagementStale);
        }
        if let Some(existing) = self.retirement_intents.get(&request.memory) {
            if existing != &intent {
                return Err(OwnerSessionError::ManagementConflict);
            }
        } else {
            container.append(&intent.encode().map_err(invalid)?)?;
            container.sync()?;
            self.retirement_intents.insert(request.memory, intent);
        }
        let tombstone = memories.tombstone(container, request.memory, request.expected_revision)?;
        container.sync()?;
        self.retired.insert(request.memory);
        Ok(tombstone)
    }

    fn admit(
        &mut self,
        container: &mut Container,
        memories: &mut MemoryStore,
        principal: &str,
        cohort_id: [u8; 32],
        proposed: ForeignMemoryReceipt,
        content: &str,
    ) -> Result<(MemoryRevision, bool), OwnerSessionError> {
        Self::validate_owner(container, &proposed)?;
        if principal != proposed.admitted_by() {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        let cohort = self
            .cohorts
            .get(&cohort_id)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if !cohort.contains(&proposed).map_err(invalid)? {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        let id = proposed.memory_id();
        if self.redacted.contains_key(&id) {
            return Err(OwnerSessionError::ManagementConflict);
        }
        let receipt = if let Some(existing) = self.receipts.get(&id) {
            if !existing.equivalent_source(&proposed) {
                return Err(OwnerSessionError::ManagementConflict);
            }
            existing.clone()
        } else {
            if memories.contains_memory(id)
                || memories
                    .terminal_at_cut(id, memories.memory_version())
                    .is_some()
            {
                return Err(OwnerSessionError::ManagementConflict);
            }
            proposed
        };
        // Check classifications and exact body *before* appending the intent.
        let draft = receipt.draft(content).map_err(invalid)?;
        reliquary_memory_core::validate_memory_draft(&draft)?;
        if self.births.contains(&id) {
            if memories
                .terminal_at_cut(id, memories.memory_version())
                .is_some()
            {
                return Err(OwnerSessionError::ManagementConflict);
            }
            let old = memories.revision(id, 1)?;
            if !receipt.verifies_birth(&old.record).map_err(invalid)? {
                return Err(invalid("stale foreign birth"));
            }
            return Ok((old, false));
        }
        if !self.receipts.contains_key(&id) {
            if principal != cohort.principal() {
                return Err(OwnerSessionError::ManagementEvidence);
            }
            // A durable intent precedes ordinary physical birth. If the next
            // append fails, reopen sees a pending receipt, never a forged
            // completed import. The original source can resume exactly.
            container.append(
                &ForeignReceiptFrame {
                    cohort: cohort_id,
                    receipt: receipt.clone(),
                }
                .encode()
                .map_err(invalid)?,
            )?;
            container.sync()?;
            self.receipts.insert(id, receipt.clone());
            self.receipt_cohorts.insert(id, cohort_id);
        }
        let result = memories.publish(container, None, 0, draft)?;
        container.sync()?;
        if !receipt
            .verifies_birth(&result.revision.record)
            .map_err(invalid)?
        {
            return Err(invalid("published foreign birth is inconsistent"));
        }
        self.births.insert(id);
        Ok((result.revision, result.published))
    }
}

impl CommonState {
    fn validate_foreign_retirement_refs(
        &self,
        request: &ForeignRetirementRequest,
    ) -> Result<(), OwnerSessionError> {
        if self
            .foreign_memory
            .has_foreign_dream_evidence(request.memory)
            || self
                .foreign_memory
                .has_foreign_entity_evidence(request.memory)
            || self
                .perception
                .mentions_for_memory(request.memory.0)
                .next()
                .is_some()
            || self.graph.history().any(|relation| {
                [relation.source, relation.target].contains(&NodeRef::Memory(request.memory.0))
            })
            || self.perception.relationships().any(|relationship| {
                relationship
                    .evidence
                    .iter()
                    .any(|evidence| evidence.memory_id == request.memory.0)
            })
            || self
                .ego
                .phy_publications()
                .filter_map(|publication| publication.replacement.as_ref())
                .flat_map(|text| &text.paragraphs)
                .flat_map(|paragraph| &paragraph.citations)
                .any(|citation| citation.body_id == request.body.0)
        {
            return Err(invalid(
                "foreign retirement requires joint erasure of retained derived Entity/Graph/audit evidence",
            ));
        }
        Ok(())
    }

    fn validate_foreign_vector_members(
        &self,
        cohort: [u8; 32],
        ids: &[MemoryId],
    ) -> Result<(), OwnerSessionError> {
        let cohort = self
            .foreign_memory
            .cohorts
            .get(&cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        for &id in ids {
            let receipt = self
                .foreign_memory
                .receipts
                .get(&id)
                .ok_or(OwnerSessionError::ManagementEvidence)?;
            if !self.foreign_memory.births.contains(&id)
                || !cohort.contains(receipt).map_err(invalid)?
            {
                return Err(OwnerSessionError::ManagementEvidence);
            }
            let record = self.memories.revision_record(id, None)?;
            if record.archived
                || record.body_id != receipt.body_id()
                || record.authority_kind != FOREIGN_AUTHORITY_KIND
            {
                return Err(OwnerSessionError::ManagementStale);
            }
        }
        Ok(())
    }

    pub(super) fn foreign_vector_status(
        &self,
        id: [u8; 32],
        profile: CompatibilityProfileId,
    ) -> Result<ForeignCohortVectorStatus, OwnerSessionError> {
        let cohort = self
            .foreign_memory
            .cohorts
            .get(&id)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if self.profiles.get_active(profile).is_none() {
            return Err(OwnerSessionError::ManagementMissing);
        }
        let mut status = ForeignCohortVectorStatus {
            cohort: id,
            profile: profile.0,
            unadmitted: 0,
            excluded_terminal_or_archived: 0,
            ready: 0,
            missing: 0,
        };
        for member in cohort.member_ids() {
            if !self.foreign_memory.births.contains(&member) {
                status.unadmitted += 1;
                continue;
            }
            match self.memories.revision_record(member, None) {
                Err(MemoryError::TerminalTombstone) => status.excluded_terminal_or_archived += 1,
                Ok(record) if record.archived => status.excluded_terminal_or_archived += 1,
                Ok(record) => {
                    self.validate_foreign_vector_members(id, &[member])?;
                    if self
                        .memory_vectors
                        .location(
                            profile,
                            reliquary_vector_store::MemoryBodyId(record.body_id.0),
                        )
                        .is_some()
                    {
                        status.ready += 1;
                    } else {
                        status.missing += 1;
                    }
                }
                Err(error) => return Err(error.into()),
            }
        }
        Ok(status)
    }
}

impl RelSession {
    pub fn foreign_memory_vector_input(
        &self,
        cohort: [u8; 32],
        profile: CompatibilityProfileId,
        ids: &[MemoryId],
    ) -> Result<crate::MemoryVectorInput, OwnerSessionError> {
        self.common.validate_foreign_vector_members(cohort, ids)?;
        self.memory_vector_input(profile, ids)
    }
}
impl PhySession {
    pub fn foreign_memory_vector_input(
        &self,
        cohort: [u8; 32],
        profile: CompatibilityProfileId,
        ids: &[MemoryId],
    ) -> Result<crate::MemoryVectorInput, OwnerSessionError> {
        self.common.validate_foreign_vector_members(cohort, ids)?;
        self.memory_vector_input(profile, ids)
    }
}
impl RelWriter {
    pub fn foreign_memory_vector_input(
        &self,
        cohort: [u8; 32],
        profile: CompatibilityProfileId,
        ids: &[MemoryId],
    ) -> Result<crate::MemoryVectorInput, OwnerSessionError> {
        self.session
            .foreign_memory_vector_input(cohort, profile, ids)
    }
    pub fn publish_foreign_memory_vectors(
        &mut self,
        cohort: [u8; 32],
        profile: CompatibilityProfileId,
        rows: &[crate::MemoryVectorRow],
    ) -> Result<bool, OwnerSessionError> {
        self.session.common.validate_foreign_vector_members(
            cohort,
            &rows.iter().map(|row| row.memory_id).collect::<Vec<_>>(),
        )?;
        self.publish_memory_vectors(profile, rows)
    }
}
impl PhyWriter {
    pub fn foreign_memory_vector_input(
        &self,
        cohort: [u8; 32],
        profile: CompatibilityProfileId,
        ids: &[MemoryId],
    ) -> Result<crate::MemoryVectorInput, OwnerSessionError> {
        self.common.validate_foreign_vector_members(cohort, ids)?;
        self.memory_vector_input(profile, ids)
    }
    pub fn publish_foreign_memory_vectors(
        &mut self,
        cohort: [u8; 32],
        profile: CompatibilityProfileId,
        rows: &[crate::MemoryVectorRow],
    ) -> Result<bool, OwnerSessionError> {
        self.common.validate_foreign_vector_members(
            cohort,
            &rows.iter().map(|row| row.memory_id).collect::<Vec<_>>(),
        )?;
        self.publish_memory_vectors(profile, rows)
    }
}

/// Validate the same cross-authority rule during publication and full replay.
/// Use immutable first revisions, not later lifecycle state.
pub(super) fn validate_dream_authority(
    memories: &MemoryStore,
    cut: &super::dream_batch_model::DreamBatchCut,
) -> Result<(), OwnerSessionError> {
    let foreign = |id: MemoryId| -> Result<bool, OwnerSessionError> {
        Ok(memories.revision_record(id, Some(1))?.authority_kind == FOREIGN_AUTHORITY_KIND)
    };
    if foreign(
        cut.observed
            .first()
            .ok_or(OwnerSessionError::ManagementEvidence)?
            .id,
    )? {
        for intent in &cut.lifecycles {
            if !foreign(intent.memory_id)? {
                return Err(OwnerSessionError::ManagementEvidence);
            }
        }
    }
    for change in &cut.changes {
        if change.active && change.kind == reliquary_graph::RelationKind::Supersedes {
            if let (NodeRef::Memory(newer), NodeRef::Memory(older)) = (change.source, change.target)
            {
                if foreign(MemoryId(newer))? && !foreign(MemoryId(older))? {
                    return Err(OwnerSessionError::ManagementEvidence);
                }
            }
        }
    }
    Ok(())
}

impl RelWriter {
    /// Governed low-level terminal action for an unlinked foreign birth. A
    /// product caller must authenticate and authorize this owner operator.
    pub fn retire_foreign_memory(
        &mut self,
        principal: &str,
        request: ForeignRetirementRequest,
    ) -> Result<TerminalTombstone, OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let common = &mut self.session.common;
        common.validate_foreign_retirement_refs(&request)?;
        if self
            .session
            .observations
            .requires_memory_body(&[request.body.0].into_iter().collect())
        {
            return Err(invalid(
                "foreign retirement blocked by retained observation",
            ));
        }
        let result = common.foreign_memory.retire(
            &mut self.container,
            &mut common.memories,
            principal,
            request,
        );
        if result.is_ok() {
            self.session.writer_lease_proof = self.container.writer_lease_proof();
            if let Err(error) = common.refresh_dream_index(&[request.memory]) {
                self.session.write_poisoned = true;
                return Err(error);
            }
        } else if before != self.container.writer_lease_proof()
            || matches!(&result, Err(OwnerSessionError::Container(_)))
        {
            self.session.write_poisoned = true;
        }
        result
    }
    pub fn begin_foreign_cohort(
        &mut self,
        principal: &str,
        cohort: ForeignCohortReceipt,
    ) -> Result<bool, OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let activity_cut = ForeignActivityCut::Rel {
            archive_version: self.session.archive.archive_version(),
            rel_turn: self.session.archive.rel_turn_count(),
        };
        let result = self.session.common.foreign_memory.begin(
            &mut self.container,
            principal,
            cohort,
            activity_cut,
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

    /// Low-level foreign admission. Requires a 2.3 owner, an authenticated
    /// mapping from the application gateway, and an exact classified receipt.
    /// No downstream stage is marked complete and no native import is forged.
    pub fn publish_foreign_memory(
        &mut self,
        principal: &str,
        cohort_id: [u8; 32],
        receipt: ForeignMemoryReceipt,
        content: &str,
    ) -> Result<(MemoryRevision, bool), OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let common = &mut self.session.common;
        let result = common.foreign_memory.admit(
            &mut self.container,
            &mut common.memories,
            principal,
            cohort_id,
            receipt,
            content,
        );
        match result {
            Ok((revision, published)) => {
                if let Err(error) = common.foreign_memory.enroll_freshness_birth(
                    &mut self.container,
                    &mut self.session.freshness,
                    revision.record.id,
                ) {
                    self.session.write_poisoned = true;
                    return Err(error);
                }
                self.session.writer_lease_proof = self.container.writer_lease_proof();
                if published {
                    if let Err(error) = common.refresh_dream_index(&[revision.record.id]) {
                        self.session.write_poisoned = true;
                        return Err(error);
                    }
                }
                Ok((revision, published))
            }
            Err(error) => {
                if matches!(error, OwnerSessionError::Container(_))
                    || before != self.container.writer_lease_proof()
                {
                    self.session.write_poisoned = true;
                }
                Err(error)
            }
        }
    }
}

impl PhyWriter {
    pub fn retire_foreign_memory(
        &mut self,
        principal: &str,
        request: ForeignRetirementRequest,
    ) -> Result<TerminalTombstone, OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        self.common.validate_foreign_retirement_refs(&request)?;
        if self
            .common
            .phy_observations
            .store
            .requires_memory_body(&[request.body.0].into_iter().collect())
        {
            return Err(invalid(
                "foreign retirement blocked by retained observation",
            ));
        }
        let result = self.common.foreign_memory.retire(
            &mut self.container,
            &mut self.common.memories,
            principal,
            request,
        );
        if result.is_ok() {
            self.writer_lease_proof = self.container.writer_lease_proof();
            if let Err(error) = self.common.refresh_dream_index(&[request.memory]) {
                self.poisoned = true;
                return Err(error);
            }
        } else if before != self.container.writer_lease_proof()
            || matches!(&result, Err(OwnerSessionError::Container(_)))
        {
            self.poisoned = true;
        }
        result
    }
    pub fn begin_foreign_cohort(
        &mut self,
        principal: &str,
        cohort: ForeignCohortReceipt,
    ) -> Result<bool, OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let activity_cut = ForeignActivityCut::Phy {
            settled_ordinal: self.common.dreams.settlement_count(),
        };
        let result =
            self.common
                .foreign_memory
                .begin(&mut self.container, principal, cohort, activity_cut);
        if result.is_ok() {
            self.writer_lease_proof = self.container.writer_lease_proof();
        } else if before != self.container.writer_lease_proof()
            || matches!(&result, Err(OwnerSessionError::Container(_)))
        {
            self.poisoned = true;
        }
        result
    }

    pub fn publish_foreign_memory(
        &mut self,
        principal: &str,
        cohort_id: [u8; 32],
        receipt: ForeignMemoryReceipt,
        content: &str,
    ) -> Result<(MemoryRevision, bool), OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let common = &mut self.common;
        let result = common.foreign_memory.admit(
            &mut self.container,
            &mut common.memories,
            principal,
            cohort_id,
            receipt,
            content,
        );
        match result {
            Ok((revision, published)) => {
                self.writer_lease_proof = self.container.writer_lease_proof();
                if published {
                    if let Err(error) = common.refresh_dream_index(&[revision.record.id]) {
                        self.poisoned = true;
                        return Err(error);
                    }
                }
                Ok((revision, published))
            }
            Err(error) => {
                if matches!(error, OwnerSessionError::Container(_))
                    || before != self.container.writer_lease_proof()
                {
                    self.poisoned = true;
                }
                Err(error)
            }
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use crate::records::foreign_memory::ForeignSourceIdentity;
    const OWNER: [u8; 16] = [7; 16];
    const CONTENT: &str = "A foreign memory from the workshop.";
    fn fixture(scope: ForeignOwnerScope, principal: &str) -> ForeignMemoryReceipt {
        let source = match scope {
            ForeignOwnerScope::Project => r#"{"id":"m1","namespace":"fixture","role":"assistant"}"#,
            ForeignOwnerScope::User => {
                r#"{"id":"m1","namespace":"fixture","role":"assistant","user_id":"source-user"}"#
            }
        };
        ForeignMemoryReceipt::prepare(
            OWNER,
            principal,
            ForeignSourceIdentity {
                system: "mem0".into(),
                namespace: "fixture".into(),
                record_id: "m1".into(),
            },
            scope,
            source.into(),
            CONTENT,
            Vec::new(),
            Vec::new(),
            Some("fact".into()),
            Some("project".into()),
            None,
            1,
            1,
        )
        .unwrap()
    }

    #[test]
    fn foreign_rel_admission_reopens_and_recovers_pending_receipt_without_native_authority() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let original = dir.path().join("original.rel");
        let migrated = dir.path().join("foreign.rel");
        let mut source = RelWriter::create_current_path(&original, OWNER).unwrap();
        let receipt = fixture(ForeignOwnerScope::Project, "operator");
        assert!(
            source
                .publish_foreign_memory("operator", [0; 32], receipt.clone(), CONTENT)
                .is_err()
        );
        let upgraded = source
            .container
            .upgrade_foreign_copy(&migrated, None)
            .unwrap();
        drop(upgraded);
        drop(source);
        let cohort =
            ForeignCohortReceipt::prepare(OWNER, "operator", [1; 32], [2; 32], &[receipt.clone()])
                .unwrap();
        let cohort_id = cohort.id();
        // Simulate interruption between the durable receipt and native birth.
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        assert!(writer.begin_foreign_cohort("operator", cohort).unwrap());
        writer
            .container
            .append(
                &ForeignReceiptFrame {
                    cohort: cohort_id,
                    receipt: receipt.clone(),
                }
                .encode()
                .unwrap(),
            )
            .unwrap();
        writer.container.sync().unwrap();
        writer.checkpoint = None; // Simulated crash: no stale projection is checkpointed.
        drop(writer);
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        assert!(
            writer
                .session
                .common
                .foreign_memory
                .receipt(receipt.memory_id())
                .is_some()
        );
        assert!(writer.session.current_memory(receipt.memory_id()).is_err());
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(cohort_id)
                .unwrap()
                .receipt_pending_birth,
            1
        );
        let (birth, created) = writer
            .publish_foreign_memory("operator", cohort_id, receipt.clone(), CONTENT)
            .unwrap();
        assert!(created);
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(cohort_id)
                .unwrap()
                .admitted_births,
            1
        );
        assert_eq!(birth.record.authority_kind, FOREIGN_AUTHORITY_KIND);
        assert_eq!(birth.record.lifecycle_state, "extracted");
        assert_eq!(birth.record.temporal_status, "unknown");
        let freshness_id = FreshnessMemoryId(receipt.memory_id().0);
        assert!(writer.session.freshness.has_durable_birth(freshness_id));
        assert_eq!(
            writer
                .session
                .freshness
                .record_at(freshness_id, 0)
                .unwrap()
                .unwrap()
                .admitted_at_turn,
            None
        );
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(cohort_id)
                .unwrap()
                .freshness_births,
            1
        );
        assert!(
            birth
                .record
                .source_ref
                .as_ref()
                .unwrap()
                .principal_id
                .is_none()
        );
        assert!(birth.record.source_episode_id.is_none());
        assert!(!super::super::perception_lifecycle::support::has_direct_source(&birth.record));
        assert!(
            !writer
                .publish_foreign_memory(
                    "another",
                    cohort_id,
                    fixture(ForeignOwnerScope::Project, "another"),
                    CONTENT
                )
                .unwrap()
                .1
        );
        let mut profile = CompatibilityProfile {
            id: CompatibilityProfileId([0; 32]),
            dimensions: 2,
            normalization: reliquary_vector_store::VectorNormalization::L2,
            probe_suite_version: 1,
            compatibility_policy_version: 3,
            references: [
                reliquary_vector_store::EmbeddingMode::Query,
                reliquary_vector_store::EmbeddingMode::Query,
                reliquary_vector_store::EmbeddingMode::Document,
                reliquary_vector_store::EmbeddingMode::Document,
            ]
            .into_iter()
            .map(|mode| reliquary_vector_store::CompatibilityProbeReference {
                mode,
                vector: vec![1.0, 0.0],
            })
            .collect(),
        };
        profile.id = reliquary_vector_store::profile::compatibility_profile_id(&profile);
        let profile = writer.publish_compatibility_profile(profile).unwrap();
        assert_eq!(
            writer
                .session
                .common
                .foreign_vector_status(cohort_id, profile)
                .unwrap()
                .missing,
            1
        );
        let inputs = writer
            .foreign_memory_vector_input(cohort_id, profile, &[receipt.memory_id()])
            .unwrap();
        assert!(inputs.existing()[0].is_none());
        let output = [crate::MemoryVectorRow {
            memory_id: receipt.memory_id(),
            revision: birth.record.revision,
            body_id: birth.record.body_id,
            vector: vec![1.0, 0.0],
        }];
        assert!(
            writer
                .publish_foreign_memory_vectors([0; 32], profile, &output)
                .is_err()
        );
        assert!(
            writer
                .publish_foreign_memory_vectors(cohort_id, profile, &output)
                .unwrap()
        );
        assert_eq!(
            writer
                .session
                .common
                .foreign_vector_status(cohort_id, profile)
                .unwrap()
                .ready,
            1
        );
        let prune = dir.path().join("pruned.rel");
        assert!(
            writer
                .stage_terminal_memory_prune(&prune, &[receipt.memory_id()], None)
                .unwrap_err()
                .contains("terminal Memory tombstone")
        );
        assert!(!prune.exists());
        drop(writer);
        let writer = RelWriter::open_path_current(&migrated).unwrap();
        assert_eq!(
            writer
                .session
                .common
                .foreign_vector_status(cohort_id, profile)
                .unwrap()
                .ready,
            1
        );
        assert_eq!(
            writer.session.current_memory(receipt.memory_id()).unwrap(),
            birth
        );
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .receipt(receipt.memory_id()),
            Some(&receipt)
        );
    }

    #[test]
    fn foreign_dream_settles_at_zero_without_native_begin_and_recovers_batch() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let original = dir.path().join("original.rel");
        let migrated = dir.path().join("foreign.rel");
        let source = RelWriter::create_current_path(&original, OWNER).unwrap();
        drop(
            source
                .container
                .upgrade_foreign_copy(&migrated, None)
                .unwrap(),
        );
        drop(source);
        let receipt = fixture(ForeignOwnerScope::Project, "operator");
        let cohort = ForeignCohortReceipt::prepare(
            OWNER,
            "operator",
            [17; 32],
            [18; 32],
            &[receipt.clone()],
        )
        .unwrap();
        let id = cohort.id();
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        writer.begin_foreign_cohort("operator", cohort).unwrap();
        let (birth, _) = writer
            .publish_foreign_memory("operator", id, receipt.clone(), CONTENT)
            .unwrap();
        let mut forged = receipt.draft(CONTENT).unwrap();
        forged.authority_kind = "direct".into();
        forged.mutation_id = "direct-forged-receipt".into();
        assert!(
            writer
                .session
                .common
                .memories
                .publish(&mut writer.container, Some(receipt.memory_id()), 1, forged)
                .is_err()
        );
        writer
            .commit_foreign_entity_coverage(
                "operator",
                crate::records::foreign_memory::ForeignEntityCoverageRequest {
                    cohort: id,
                    memory: receipt.memory_id(),
                    body: receipt.body_id(),
                    receipt_digest: receipt.digest().unwrap(),
                    model: "synthetic-coverage".into(),
                    route_contract_digest: None,
                    known: vec![],
                    discovered: vec![],
                    overlapping_additions: 0,
                    overlapping: vec![],
                },
            )
            .unwrap();
        let mut profile = CompatibilityProfile {
            id: CompatibilityProfileId([0; 32]),
            dimensions: 2,
            normalization: reliquary_vector_store::VectorNormalization::L2,
            probe_suite_version: 1,
            compatibility_policy_version: 3,
            references: [
                reliquary_vector_store::EmbeddingMode::Query,
                reliquary_vector_store::EmbeddingMode::Query,
                reliquary_vector_store::EmbeddingMode::Document,
                reliquary_vector_store::EmbeddingMode::Document,
            ]
            .into_iter()
            .map(|mode| reliquary_vector_store::CompatibilityProbeReference {
                mode,
                vector: vec![1.0, 0.0],
            })
            .collect(),
        };
        profile.id = reliquary_vector_store::profile::compatibility_profile_id(&profile);
        let profile = writer.publish_compatibility_profile(profile).unwrap();
        assert!(
            writer
                .begin_foreign_dream("operator", id, receipt.memory_id(), profile, &[])
                .is_err()
        );
        writer
            .publish_foreign_memory_vectors(
                id,
                profile,
                &[crate::MemoryVectorRow {
                    memory_id: receipt.memory_id(),
                    revision: birth.record.revision,
                    body_id: receipt.body_id(),
                    vector: vec![1.0, 0.0],
                }],
            )
            .unwrap();
        let observed = crate::DreamMemoryCut {
            id: receipt.memory_id(),
            revision: 1,
            body_id: receipt.body_id(),
        };
        assert!(
            writer
                .begin_initial_dream_pass("not-native".into(), observed, 1)
                .is_err()
        );
        let begin = writer
            .begin_foreign_dream("operator", id, receipt.memory_id(), profile, &[])
            .unwrap();
        assert!(matches!(
            begin.activity,
            ForeignActivityCut::Rel { rel_turn: 0, .. }
        ));
        let cut = crate::DreamBatchCut {
            owner: OWNER,
            publication_id: begin.publication,
            graph_version: begin.graph_version,
            observed: vec![observed],
            pairs: vec![],
            changes: vec![],
            lifecycles: vec![crate::DreamLifecyclePublication {
                memory_id: receipt.memory_id(),
                lifecycle_state: "knowledge".into(),
                archived: false,
                superseded_by: None,
            }],
            updated_at_ns: 2,
        };
        assert!(writer.commit_dream_batch(cut.clone()).is_err());
        assert!(
            writer
                .commit_foreign_dream_batch("wrong-operator", id, cut.clone())
                .is_err()
        );
        assert!(
            writer
                .commit_foreign_dream_batch("operator", id, cut)
                .unwrap()
        );
        assert_eq!(
            writer
                .session
                .management_read()
                .foreign_dream_stage_status(id)
                .unwrap()
                .publication_pending_settlement,
            1
        );
        // Crash after a real lifecycle publication, before foreign admission.
        writer.checkpoint = None;
        drop(writer);
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        assert!(
            !writer
                .session
                .common
                .dreams
                .first_pass(receipt.memory_id())
                .is_some()
        );
        let freshness_id = FreshnessMemoryId(receipt.memory_id().0);
        assert_eq!(
            writer
                .session
                .freshness
                .record_at(freshness_id, 0)
                .unwrap()
                .unwrap()
                .admitted_at_turn,
            None
        );
        assert!(
            writer
                .settle_foreign_dream("operator", id, receipt.memory_id())
                .unwrap()
        );
        assert!(
            !writer
                .settle_foreign_dream("operator", id, receipt.memory_id())
                .unwrap()
        );
        assert_eq!(
            writer
                .session
                .freshness
                .record_at(freshness_id, 0)
                .unwrap()
                .unwrap()
                .admitted_at_turn,
            Some(0)
        );
        assert_eq!(
            writer
                .session
                .management_read()
                .foreign_dream_stage_status(id)
                .unwrap()
                .complete,
            1
        );
        let current = writer.session.current_memory(receipt.memory_id()).unwrap();
        assert_eq!(current.record.lifecycle_state, "knowledge");
        assert_eq!(current.record.authority_kind, FOREIGN_AUTHORITY_KIND);
        drop(writer);
        let writer = RelWriter::open_path_current(&migrated).unwrap();
        assert_eq!(
            writer
                .session
                .management_read()
                .foreign_dream_stage_status(id)
                .unwrap()
                .complete,
            1
        );
        assert_eq!(
            writer
                .session
                .freshness
                .foreign_admitted_coordinate(freshness_id),
            Some(0)
        );
    }

    #[test]
    fn foreign_linked_entity_graph_retirement_is_fail_closed() {
        use reliquary_graph::{RelationChange, RelationKind, RelationOrigin};
        use reliquary_perception_store::EntityResolutionReason;
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let original = dir.path().join("original.rel");
        let migrated = dir.path().join("foreign.rel");
        let source = RelWriter::create_current_path(&original, OWNER).unwrap();
        drop(
            source
                .container
                .upgrade_foreign_copy(&migrated, None)
                .unwrap(),
        );
        drop(source);
        let receipt = fixture(ForeignOwnerScope::Project, "operator");
        let cohort = ForeignCohortReceipt::prepare(
            OWNER,
            "operator",
            [15; 32],
            [16; 32],
            &[receipt.clone()],
        )
        .unwrap();
        let id = cohort.id();
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        writer.begin_foreign_cohort("operator", cohort).unwrap();
        writer
            .publish_foreign_memory("operator", id, receipt.clone(), CONTENT)
            .unwrap();
        let start = CONTENT.find("workshop").unwrap() as u32;
        let key = MemoryEntityMentionKey {
            memory_id: receipt.memory_id().0,
            field: MemoryTextField::Content,
            start_byte: start,
            end_byte: start + 8,
        };
        let native = EntityMentionCommit {
            owner_id: OWNER,
            memory_revision: 1,
            body_id: receipt.body_id(),
            key,
            surface: "workshop".into(),
            expected_revision: 0,
            updated_at_ns: 2,
            status: MemoryEntityResolutionStatus::Unresolved {
                reason: EntityResolutionReason::NamedReferent,
            },
            target_revisions: Vec::new(),
            new_entity: Some(("place".into(), "workshop".into())),
        };
        assert!(
            writer
                .commit_entity_mention(native)
                .unwrap_err()
                .to_string()
                .contains("foreign Entity")
        );
        writer
            .commit_foreign_entity_coverage(
                "operator",
                crate::records::foreign_memory::ForeignEntityCoverageRequest {
                    cohort: id,
                    memory: receipt.memory_id(),
                    body: receipt.body_id(),
                    receipt_digest: receipt.digest().unwrap(),
                    model: "synthetic-coverage".into(),
                    route_contract_digest: None,
                    known: Vec::new(),
                    discovered: vec![key],
                    overlapping_additions: 0,
                    overlapping: Vec::new(),
                },
            )
            .unwrap();
        // Publish the actual distinct foreign Entity decision; mixed-domain
        // retirement must still fail closed while derived evidence exists.
        let foreign = EntityMentionCommit {
            owner_id: OWNER,
            memory_revision: 1,
            body_id: receipt.body_id(),
            key,
            surface: "workshop".into(),
            expected_revision: 0,
            updated_at_ns: 2,
            status: MemoryEntityResolutionStatus::Unresolved {
                reason: EntityResolutionReason::NamedReferent,
            },
            target_revisions: Vec::new(),
            new_entity: Some(("place".into(), "synthetic derived entity".into())),
        };
        let value = writer
            .commit_foreign_entity_mention(
                "operator",
                crate::records::foreign_memory::ForeignEntityRequest {
                    cohort: id,
                    source_entity_id: None,
                    proof: crate::records::foreign_memory::ForeignEntityDecisionProof::Evaluated {
                        model: "synthetic".into(),
                        route_contract_digest: None,
                    },
                    command: foreign,
                },
            )
            .unwrap();
        let MemoryEntityResolutionStatus::Resolved { entity_id, .. } = value.status else {
            panic!("foreign Entity not resolved")
        };
        let common = &mut writer.session.common;
        let entity = common.perception.entity(entity_id).unwrap().clone();
        let grant =
            GraphAdmission::for_changes(OWNER, [receipt.memory_id().0], [(entity.id.0, false)]);
        common
            .graph
            .put(
                &mut writer.container,
                &grant,
                &[RelationChange {
                    source: NodeRef::Memory(receipt.memory_id().0),
                    target: NodeRef::Entity(entity.id.0),
                    kind: RelationKind::EntityAssociation,
                    active: true,
                    origin: RelationOrigin::Perception,
                }],
            )
            .unwrap();
        writer.container.sync().unwrap();
        writer.checkpoint = None;
        drop(writer);
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        let request = ForeignRetirementRequest {
            owner: OWNER,
            memory: receipt.memory_id(),
            expected_revision: 1,
            body: receipt.body_id(),
            receipt_digest: receipt.digest().unwrap(),
        };
        assert!(
            writer
                .retire_foreign_memory("operator", request)
                .unwrap_err()
                .to_string()
                .contains("joint erasure")
        );
        assert!(
            writer
                .session
                .common
                .memories
                .current(receipt.memory_id())
                .is_ok()
        );
        assert!(
            writer
                .session
                .common
                .foreign_memory
                .retirement_intents
                .is_empty()
        );
        assert!(
            writer
                .stage_terminal_memory_prune(
                    &dir.path().join("must-not-exist.rel"),
                    &[receipt.memory_id()],
                    None
                )
                .is_err()
        );
        assert!(!dir.path().join("must-not-exist.rel").exists());
        // Even the synthetic link supplies no native direct identity quote.
        let evidence = writer.session.identity_evidence(entity.id).unwrap();
        assert!(evidence.is_none_or(|value| value.mentions.is_empty()));
    }

    #[test]
    fn foreign_terminal_prune_erases_receipt_and_body_but_retains_verified_witness() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let original = dir.path().join("original.rel");
        let migrated = dir.path().join("foreign.rel");
        let pruned = dir.path().join("pruned.rel");
        let source = RelWriter::create_current_path(&original, OWNER).unwrap();
        drop(
            source
                .container
                .upgrade_foreign_copy(&migrated, None)
                .unwrap(),
        );
        drop(source);
        let content = "SyntheticSensitiveEntity worked on a private prototype.";
        let receipt = ForeignMemoryReceipt::prepare(OWNER, "operator", ForeignSourceIdentity { system: "mem0".into(), namespace: "synthetic-namespace".into(), record_id: "source-private-id".into() }, ForeignOwnerScope::Project,
            r#"{"id":"source-private-id","metadata":{"source_actor":"SyntheticSourceActor"},"namespace":"synthetic-namespace"}"#.into(), content,
            vec![crate::records::foreign_memory::ForeignEntityEvidence { entity_id: "source-entity-id".into(), label: "SyntheticSensitiveEntity".into(), kind: "PROPER".into(), source_scope: [None, None, None], span: Some([0,24]) }], Vec::new(), Some("fact".into()), Some("project".into()), None, 1, 1).unwrap();
        let cohort = ForeignCohortReceipt::prepare(
            OWNER,
            "operator",
            [13; 32],
            [14; 32],
            &[receipt.clone()],
        )
        .unwrap();
        let id = cohort.id();
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        writer
            .begin_foreign_cohort("operator", cohort.clone())
            .unwrap();
        writer
            .publish_foreign_memory("operator", id, receipt.clone(), content)
            .unwrap();
        let request = ForeignRetirementRequest {
            owner: OWNER,
            memory: receipt.memory_id(),
            expected_revision: 1,
            body: receipt.body_id(),
            receipt_digest: receipt.digest().unwrap(),
        };
        assert!(
            writer
                .retire_foreign_memory("other-operator", request)
                .is_err()
        );
        let tombstone = writer.retire_foreign_memory("operator", request).unwrap();
        assert_eq!(
            writer.retire_foreign_memory("operator", request).unwrap(),
            tombstone
        );
        writer.container.sync().unwrap();
        writer.checkpoint = None;
        drop(writer);
        let before = std::fs::read(&migrated).unwrap();
        let writer = RelWriter::open_path_current(&migrated).unwrap();
        let contains = |data: &[u8], secret: &str| {
            data.windows(secret.len())
                .any(|window| window == secret.as_bytes())
        };
        assert!(contains(&before, "SyntheticSourceActor"));
        assert!(contains(&before, content));
        let report = writer
            .stage_terminal_memory_prune(&pruned, &[receipt.memory_id()], None)
            .unwrap();
        assert_eq!(report.pruned_memories, 1);
        drop(writer);
        assert_eq!(std::fs::read(&migrated).unwrap(), before);
        let after = std::fs::read(&pruned).unwrap();
        for secret in [
            content,
            "SyntheticSourceActor",
            "SyntheticSensitiveEntity",
            "source-private-id",
            "source-entity-id",
            "synthetic-namespace",
        ] {
            assert!(
                !contains(&after, secret),
                "sensitive source retained: {secret}"
            );
        }
        assert!(contains(&after, "RELFMEM2"));
        let mut read = RelWriter::open_path_current(&pruned).unwrap();
        assert!(
            read.session
                .common
                .foreign_memory
                .receipt(receipt.memory_id())
                .is_none()
        );
        let witness = read
            .session
            .common
            .foreign_memory
            .redacted
            .get(&receipt.memory_id())
            .unwrap();
        assert_eq!(witness.receipt_digest, receipt.digest().unwrap());
        assert_eq!(
            witness.source_fingerprint,
            receipt.source_fingerprint().unwrap()
        );
        assert!(
            read.session
                .common
                .memories
                .terminal_at_cut(
                    receipt.memory_id(),
                    read.session.common.memories.memory_version()
                )
                .is_some()
        );
        assert!(
            read.session
                .freshness
                .has_durable_birth(FreshnessMemoryId(receipt.memory_id().0))
        );
        assert!(
            read.publish_foreign_memory("operator", id, receipt, content)
                .is_err()
        );
    }

    #[test]
    fn foreign_freshness_recovers_missing_baseline_without_native_admission() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let original = dir.path().join("original.rel");
        let migrated = dir.path().join("foreign.rel");
        let source = RelWriter::create_current_path(&original, OWNER).unwrap();
        drop(
            source
                .container
                .upgrade_foreign_copy(&migrated, None)
                .unwrap(),
        );
        drop(source);
        let receipt = fixture(ForeignOwnerScope::Project, "operator");
        let cohort = ForeignCohortReceipt::prepare(
            OWNER,
            "operator",
            [11; 32],
            [12; 32],
            &[receipt.clone()],
        )
        .unwrap();
        let id = cohort.id();
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        writer.begin_foreign_cohort("operator", cohort).unwrap();
        let common = &mut writer.session.common;
        // Crash after the exact Memory birth but before the baseline carrier.
        common
            .foreign_memory
            .admit(
                &mut writer.container,
                &mut common.memories,
                "operator",
                id,
                receipt.clone(),
                CONTENT,
            )
            .unwrap();
        writer.checkpoint = None;
        drop(writer);
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        let freshness_id = FreshnessMemoryId(receipt.memory_id().0);
        assert!(!writer.session.freshness.has_durable_birth(freshness_id));
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(id)
                .unwrap()
                .admitted_births,
            1
        );
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(id)
                .unwrap()
                .freshness_births,
            0
        );
        assert!(
            !writer
                .publish_foreign_memory("operator", id, receipt.clone(), CONTENT)
                .unwrap()
                .1
        );
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(id)
                .unwrap()
                .freshness_births,
            1
        );
        assert_eq!(
            writer
                .session
                .freshness
                .record_at(freshness_id, 0)
                .unwrap()
                .unwrap()
                .admitted_at_turn,
            None
        );
        drop(writer);
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        assert!(writer.session.freshness.has_durable_birth(freshness_id));
        assert_eq!(
            writer
                .session
                .freshness
                .record_at(freshness_id, 0)
                .unwrap()
                .unwrap()
                .admitted_at_turn,
            None
        );
        let mut forged = writer
            .session
            .common
            .foreign_memory
            .expected_freshness_birth(receipt.memory_id())
            .unwrap();
        forged.rel_turn = 99;
        writer.container.append(&forged.encode().unwrap()).unwrap();
        writer.container.sync().unwrap();
        writer.checkpoint = None;
        drop(writer);
        assert!(RelWriter::open_path_current(&migrated).is_err());
    }

    #[test]
    fn foreign_rel_cohort_cut_is_physical_zero_and_retry_does_not_reanchor() {
        use sha2::{Digest, Sha256};
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let original = dir.path().join("original.rel");
        let migrated = dir.path().join("foreign.rel");
        let source = RelWriter::create_current_path(&original, OWNER).unwrap();
        drop(
            source
                .container
                .upgrade_foreign_copy(&migrated, None)
                .unwrap(),
        );
        drop(source);
        let receipt = fixture(ForeignOwnerScope::Project, "operator");
        let cohort =
            ForeignCohortReceipt::prepare(OWNER, "operator", [5; 32], [6; 32], &[receipt.clone()])
                .unwrap();
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        let first = cohort.id();
        assert!(
            writer
                .begin_foreign_cohort("operator", cohort.clone())
                .unwrap()
        );
        let zero = ForeignActivityCut::Rel {
            archive_version: writer.session.archive.archive_version(),
            rel_turn: 0,
        };
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(first)
                .unwrap()
                .activity_cut,
            zero
        );
        let content = "A real native local turn".to_string();
        writer
            .import_accepted_archive_turn(
                writer.session.archive.archive_version() + 1,
                reliquary_archive::Node {
                    id: "real-turn".into(),
                    conversation_id: "real-conversation".into(),
                    parent_id: None,
                    role: "user".into(),
                    principal_id: Some("operator".into()),
                    timestamp_ns: 10,
                    content_id: reliquary_archive::ContentId(
                        Sha256::digest(content.as_bytes()).into(),
                    ),
                },
                content,
            )
            .unwrap();
        let duplicate =
            ForeignCohortReceipt::prepare(OWNER, "operator", [7; 32], [8; 32], &[receipt.clone()])
                .unwrap();
        assert!(matches!(
            writer.begin_foreign_cohort("operator", duplicate),
            Err(OwnerSessionError::ManagementConflict)
        ));
        let later_source = ForeignMemoryReceipt::prepare(
            OWNER,
            "operator",
            ForeignSourceIdentity {
                system: "mem0".into(),
                namespace: "fixture".into(),
                record_id: "m2".into(),
            },
            ForeignOwnerScope::Project,
            r#"{"id":"m2","namespace":"fixture","role":"assistant"}"#.into(),
            CONTENT,
            Vec::new(),
            Vec::new(),
            Some("fact".into()),
            Some("project".into()),
            None,
            1,
            1,
        )
        .unwrap();
        let later =
            ForeignCohortReceipt::prepare(OWNER, "operator", [7; 32], [8; 32], &[later_source])
                .unwrap();
        let later_id = later.id();
        assert!(writer.begin_foreign_cohort("operator", later).unwrap());
        let nonzero = ForeignActivityCut::Rel {
            archive_version: writer.session.archive.archive_version(),
            rel_turn: writer.session.archive.rel_turn_count(),
        };
        assert!(matches!(
            nonzero,
            ForeignActivityCut::Rel { rel_turn: 1, .. }
        ));
        assert!(!writer.begin_foreign_cohort("operator", cohort).unwrap());
        drop(writer);
        let mut writer = RelWriter::open_path_current(&migrated).unwrap();
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(first)
                .unwrap()
                .activity_cut,
            zero
        );
        assert_eq!(
            writer
                .session
                .common
                .foreign_memory
                .status(later_id)
                .unwrap()
                .activity_cut,
            nonzero
        );
        let mut forged =
            ForeignCohortReceipt::prepare(OWNER, "operator", [9; 32], [10; 32], &[receipt])
                .unwrap();
        forged.bind_activity_cut(zero).unwrap();
        writer
            .container
            .append(&forged.encode_frame().unwrap())
            .unwrap();
        writer.container.sync().unwrap();
        writer.checkpoint = None;
        drop(writer);
        let error = match RelWriter::open_path_current(&migrated) {
            Ok(_) => panic!("forged cohort cut accepted"),
            Err(e) => e,
        };
        assert!(
            error.to_string().contains("foreign cohort activity cut"),
            "{error}"
        );
    }

    #[test]
    fn foreign_phy_requires_private_scope_and_retains_distinct_authority() {
        let parent = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&parent).unwrap();
        let dir = tempfile::tempdir_in(parent).unwrap();
        let original = dir.path().join("original.phy");
        let migrated = dir.path().join("foreign.phy");
        let source = PhyWriter::create_path(&original, OWNER).unwrap();
        let upgraded = source
            .container
            .upgrade_foreign_copy(&migrated, None)
            .unwrap();
        drop(upgraded);
        drop(source);
        let mut writer = PhyWriter::open_path_current(&migrated).unwrap();
        assert!(
            writer
                .publish_foreign_memory(
                    "operator",
                    [0; 32],
                    fixture(ForeignOwnerScope::Project, "operator"),
                    CONTENT
                )
                .is_err()
        );
        let receipt = fixture(ForeignOwnerScope::User, "operator");
        let cohort =
            ForeignCohortReceipt::prepare(OWNER, "operator", [3; 32], [4; 32], &[receipt.clone()])
                .unwrap();
        let cohort_id = cohort.id();
        assert!(writer.begin_foreign_cohort("operator", cohort).unwrap());
        let (birth, created) = writer
            .publish_foreign_memory("operator", cohort_id, receipt.clone(), CONTENT)
            .unwrap();
        assert!(created);
        assert_eq!(
            writer
                .common
                .foreign_memory
                .status(cohort_id)
                .unwrap()
                .activity_cut,
            ForeignActivityCut::Phy { settled_ordinal: 0 }
        );
        assert_eq!(birth.record.scope, "user");
        assert_eq!(birth.record.authority_kind, FOREIGN_AUTHORITY_KIND);
        drop(writer);
        let writer = PhyWriter::open_path_current(&migrated).unwrap();
        let read = writer.management_read().unwrap();
        assert_eq!(
            read.foreign_cohort_status(cohort_id).unwrap().activity_cut,
            ForeignActivityCut::Phy { settled_ordinal: 0 }
        );
        assert_eq!(
            read.foreign_memory_receipt(receipt.memory_id()),
            Some(&receipt)
        );
    }
}
