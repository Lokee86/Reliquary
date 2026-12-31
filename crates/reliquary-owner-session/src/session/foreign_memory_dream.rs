//! Distinct foreign first-cycle Dream proof over existing evaluated Dream batches.
use super::*;
use crate::DreamBatchCut;
use crate::records::foreign_memory::{
    ForeignDreamBegin, ForeignDreamSettlement, ForeignDreamStageStatus,
};

#[derive(Default, Serialize, Deserialize)]
pub(super) struct ForeignDreamHistory {
    begins: BTreeMap<MemoryId, ForeignDreamBegin>,
    batches: BTreeSet<MemoryId>,
    settlements: BTreeMap<MemoryId, ForeignDreamSettlement>,
}
fn cut(record: &reliquary_memory_core::MemoryRecord) -> crate::DreamMemoryCut {
    crate::DreamMemoryCut {
        id: record.id,
        revision: record.revision,
        body_id: record.body_id,
    }
}
impl ForeignMemoryHistory {
    pub(in crate::session) fn foreign_dream_candidate_ready(
        &self,
        record: &reliquary_memory_core::MemoryRecord,
    ) -> bool {
        super::super::dream_maintenance::active_for_dream(record)
            && (record.authority_kind != FOREIGN_AUTHORITY_KIND
                || self.dreams.settlements.contains_key(&record.id))
    }
    pub(in crate::session) fn foreign_dream_begin(
        &self,
        id: MemoryId,
    ) -> Option<&ForeignDreamBegin> {
        self.dreams.begins.get(&id)
    }
    pub(in crate::session) fn foreign_dream_settled(&self, id: MemoryId) -> bool {
        self.dreams.settlements.contains_key(&id)
    }
    pub(in crate::session) fn has_foreign_dream_evidence(&self, id: MemoryId) -> bool {
        self.dreams.begins.contains_key(&id)
    }
    pub(in crate::session) fn foreign_dream_status(
        &self,
        cohort: [u8; 32],
    ) -> Result<ForeignDreamStageStatus, OwnerSessionError> {
        let source = self
            .cohorts
            .get(&cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let mut out = ForeignDreamStageStatus {
            cohort,
            blocked_entity_or_birth: 0,
            pending: 0,
            frontier_pending: 0,
            publication_pending_settlement: 0,
            complete: 0,
        };
        for id in source.member_ids() {
            if self.dreams.settlements.contains_key(&id) {
                out.complete += 1;
            } else if self.dreams.batches.contains(&id) {
                out.publication_pending_settlement += 1;
            } else if self.dreams.begins.contains_key(&id) {
                out.frontier_pending += 1;
            } else if !self.births.contains(&id) || !self.foreign_entity_ready(id) {
                out.blocked_entity_or_birth += 1;
            } else {
                out.pending += 1;
            }
        }
        Ok(out)
    }
    fn validate_dream_begin(
        &self,
        begin: &ForeignDreamBegin,
        memories: &MemoryStore,
    ) -> Result<(), OwnerSessionError> {
        let receipt = self
            .receipts
            .get(&begin.source.id)
            .ok_or_else(|| invalid("foreign Dream lacks source receipt"))?;
        let cohort = self
            .cohorts
            .get(&begin.cohort)
            .ok_or_else(|| invalid("foreign Dream lacks cohort"))?;
        if begin.owner != receipt.owner()
            || !cohort.contains(receipt).map_err(invalid)?
            || begin.receipt_digest != receipt.digest().map_err(invalid)?
            || begin.source.body_id != receipt.body_id()
            || !self.foreign_entity_ready(begin.source.id)
            || self.retired.contains(&begin.source.id)
        {
            return Err(invalid("foreign Dream source or context proof mismatch"));
        }
        let source = memories
            .record_at_cut(begin.source.id, begin.memory_version)
            .ok_or(OwnerSessionError::StaleDreamCut)?;
        if cut(source) != begin.source
            || source.authority_kind != FOREIGN_AUTHORITY_KIND
            || source.lifecycle_state != "extracted"
            || source.archived
        {
            return Err(OwnerSessionError::StaleDreamCut);
        }
        let mut ids = BTreeSet::from([begin.source.id]);
        for candidate in &begin.candidates {
            let record = memories
                .record_at_cut(candidate.id, begin.memory_version)
                .ok_or(OwnerSessionError::StaleDreamCut)?;
            if !ids.insert(candidate.id)
                || cut(record) != *candidate
                || !self.foreign_dream_candidate_ready(record)
            {
                return Err(OwnerSessionError::StaleDreamCut);
            }
        }
        Ok(())
    }
    pub(super) fn replay_dream_begin(
        &mut self,
        begin: ForeignDreamBegin,
        memories: &MemoryStore,
    ) -> Result<(), OwnerSessionError> {
        self.validate_dream_begin(&begin, memories)?;
        if self.dreams.begins.insert(begin.source.id, begin).is_some() {
            return Err(invalid("duplicate foreign Dream frontier"));
        }
        Ok(())
    }
    fn authorize_foreign_dream_batch(
        &self,
        principal: &str,
        cohort: [u8; 32],
        cut: &DreamBatchCut,
        graph: &GraphStore,
    ) -> Result<(), OwnerSessionError> {
        let root = cut
            .observed
            .first()
            .ok_or(OwnerSessionError::StaleDreamCut)?;
        let begin = self
            .dreams
            .begins
            .get(&root.id)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let scope = self
            .cohorts
            .get(&cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if begin.cohort != cohort || scope.principal() != principal {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        self.validate_foreign_dream_batch(cut, graph)
    }
    pub(in crate::session) fn validate_foreign_dream_batch(
        &self,
        cut: &DreamBatchCut,
        graph: &GraphStore,
    ) -> Result<(), OwnerSessionError> {
        let root = cut
            .observed
            .first()
            .ok_or(OwnerSessionError::StaleDreamCut)?;
        let begin = self
            .dreams
            .begins
            .get(&root.id)
            .ok_or_else(|| invalid("foreign Dream batch lacks distinct frontier"))?;
        let expected = begin
            .candidates
            .iter()
            .map(|c| c.id)
            .collect::<BTreeSet<_>>();
        let evaluated = cut
            .pairs
            .iter()
            .map(|p| p.candidate)
            .collect::<BTreeSet<_>>();
        if begin.owner != cut.owner
            || begin.publication != cut.publication_id
            || begin.source != *root
            || begin.graph_version != cut.graph_version
            || expected != evaluated
            || cut.pairs.len() != expected.len()
            || cut.pairs.iter().any(|p| p.source != root.id)
            || begin.candidates.iter().any(|c| !cut.observed.contains(c))
            || !cut.lifecycles.iter().any(|intent| {
                intent.memory_id == root.id
                    && (intent.lifecycle_state == "knowledge" || intent.archived)
            })
        {
            return Err(invalid(
                "foreign Dream batch does not settle its pinned frontier and source lifecycle",
            ));
        }
        if !graph.duplicate_history().covers_at(
            begin.graph_version,
            std::iter::once(begin.source.id.0).chain(begin.candidates.iter().map(|c| c.id.0)),
            cut.observed.iter().map(|o| o.id.0),
        )? {
            return Err(invalid(
                "foreign Dream observed unrelated duplicate context",
            ));
        }
        Ok(())
    }
    pub(in crate::session) fn accept_foreign_dream_batch(
        &mut self,
        cut: &DreamBatchCut,
        graph: &GraphStore,
    ) -> Result<(), OwnerSessionError> {
        self.validate_foreign_dream_batch(cut, graph)?;
        if !self.dreams.batches.insert(cut.observed[0].id) {
            return Err(invalid("duplicate foreign Dream batch publication"));
        }
        Ok(())
    }
    fn validate_dream_settlement(
        &self,
        settlement: &ForeignDreamSettlement,
        memories: &MemoryStore,
    ) -> Result<(), OwnerSessionError> {
        let id = settlement.result.id;
        let begin = self
            .dreams
            .begins
            .get(&id)
            .ok_or_else(|| invalid("foreign Dream settlement lacks frontier"))?;
        let result = memories
            .record_at_cut(id, settlement.memory_version)
            .ok_or(OwnerSessionError::StaleDreamCut)?;
        if !self.dreams.batches.contains(&id)
            || settlement.owner != begin.owner
            || settlement.cohort != begin.cohort
            || settlement.publication != begin.publication
            || settlement.graph_version < begin.graph_version
            || cut(result) != settlement.result
            || result.body_id != begin.source.body_id
            || result.authority_kind != FOREIGN_AUTHORITY_KIND
            || result.revision != begin.source.revision + 1
            || (!result.archived && result.lifecycle_state != "knowledge")
            || settlement.admit == result.archived
        {
            return Err(invalid(
                "foreign Dream settlement differs from actual evaluated result",
            ));
        }
        Ok(())
    }
    pub(super) fn replay_dream_settlement(
        &mut self,
        settlement: ForeignDreamSettlement,
        memories: &MemoryStore,
    ) -> Result<(), OwnerSessionError> {
        self.validate_dream_settlement(&settlement, memories)?;
        if self
            .dreams
            .settlements
            .insert(settlement.result.id, settlement)
            .is_some()
        {
            return Err(invalid("duplicate foreign Dream settlement"));
        }
        Ok(())
    }
    fn freshness_admission(
        &self,
        settlement: &ForeignDreamSettlement,
        freshness: &FreshnessStore,
    ) -> Result<Vec<Vec<u8>>, String> {
        let id = settlement.result.id;
        let baseline = self
            .freshness_births
            .get(&id)
            .ok_or("foreign Dream settlement lacks Freshness birth baseline")?;
        let ForeignActivityCut::Rel { rel_turn, .. } = settlement.activity else {
            return Err("foreign REL Dream settlement lacks local coordinate".into());
        };
        freshness.prepare_foreign_dream_admission(
            FreshnessMemoryId(id.0),
            baseline.rel_turn,
            rel_turn,
            settlement.admit,
        )
    }
    pub(in crate::session) fn decode_foreign_dream_freshness(
        &self,
        frame: &[u8],
        freshness: &FreshnessStore,
    ) -> Result<Vec<Vec<u8>>, String> {
        let settlement = ForeignDreamSettlement::decode(frame)?;
        if self.dreams.settlements.get(&settlement.result.id) != Some(&settlement) {
            return Err("foreign Dream settlement not admitted".into());
        }
        self.freshness_admission(&settlement, freshness)
    }
    pub(super) fn expected_foreign_freshness_admission(&self, id: MemoryId) -> Option<u64> {
        let s = self.dreams.settlements.get(&id)?;
        match s.activity {
            ForeignActivityCut::Rel { rel_turn, .. } if s.admit => Some(rel_turn),
            _ => None,
        }
    }
}
impl CommonState {
    fn prepare_foreign_dream_begin(
        &mut self,
        container: &mut Container,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
        profile: CompatibilityProfileId,
        candidates: &[MemoryId],
        activity: ForeignActivityCut,
    ) -> Result<ForeignDreamBegin, OwnerSessionError> {
        let history = &mut self.foreign_memory;
        let receipt = history
            .receipts
            .get(&source)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let scope = history
            .cohorts
            .get(&cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if scope.principal() != principal
            || scope.owner() != container.owner_id()
            || !scope.contains(receipt).map_err(invalid)?
            || !history.enabled
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        if let Some(existing) = history.dreams.begins.get(&source) {
            if existing.cohort != cohort || existing.profile != profile {
                return Err(OwnerSessionError::ManagementConflict);
            }
            return Ok(existing.clone());
        }
        if candidates.len() > 16 || self.profiles.get_active(profile).is_none() {
            return Err(OwnerSessionError::ManagementMissing);
        }
        let record = self.memories.revision_record(source, None)?;
        let source_cut = cut(record);
        let mut candidate_cuts = Vec::new();
        let mut seen = BTreeSet::from([source]);
        for &id in candidates {
            let candidate = self.memories.revision_record(id, None)?;
            if !seen.insert(id) || !history.foreign_dream_candidate_ready(candidate) {
                return Err(OwnerSessionError::StaleDreamCut);
            }
            candidate_cuts.push(cut(candidate));
        }
        for observed in std::iter::once(&source_cut).chain(candidate_cuts.iter()) {
            if self
                .memory_vectors
                .location(
                    profile,
                    reliquary_vector_store::MemoryBodyId(observed.body_id.0),
                )
                .is_none()
            {
                return Err(invalid("foreign Dream requires rebuilt destination vector"));
            }
        }
        let graph_version = self.graph.graph_version();
        let receipt_digest = receipt.digest().map_err(invalid)?;
        let begin = ForeignDreamBegin {
            owner: container.owner_id(),
            cohort,
            receipt_digest,
            publication: ForeignDreamBegin::publication_id(
                container.owner_id(),
                cohort,
                source,
                receipt_digest,
            ),
            source: source_cut,
            candidates: candidate_cuts,
            profile,
            memory_version: self.memories.memory_version(),
            graph_version,
            activity,
        };
        history.validate_dream_begin(&begin, &self.memories)?;
        container.append(&begin.encode().map_err(invalid)?)?;
        container.sync()?;
        history.dreams.begins.insert(source, begin.clone());
        Ok(begin)
    }
    fn prepare_foreign_dream_settlement(
        &self,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
        activity: ForeignActivityCut,
    ) -> Result<Option<ForeignDreamSettlement>, OwnerSessionError> {
        let h = &self.foreign_memory;
        let begin = h
            .dreams
            .begins
            .get(&source)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let scope = h
            .cohorts
            .get(&cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if begin.cohort != cohort || scope.principal() != principal {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        if h.dreams.settlements.contains_key(&source) {
            return Ok(None);
        }
        let result = self.memories.revision_record(source, None)?;
        let settlement = ForeignDreamSettlement {
            owner: begin.owner,
            cohort,
            publication: begin.publication,
            result: cut(result),
            activity,
            memory_version: self.memories.memory_version(),
            graph_version: self.graph.graph_version(),
            admit: !result.archived,
        };
        h.validate_dream_settlement(&settlement, &self.memories)?;
        Ok(Some(settlement))
    }
}
impl RelWriter {
    pub fn commit_foreign_dream_batch(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        cut: DreamBatchCut,
    ) -> Result<bool, OwnerSessionError> {
        self.ensure_write_ready()?;
        self.session
            .common
            .foreign_memory
            .authorize_foreign_dream_batch(principal, cohort, &cut, &self.session.common.graph)?;
        self.commit_dream_batch_after_fence(cut)
    }
    pub fn begin_foreign_dream(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
        profile: CompatibilityProfileId,
        candidates: &[MemoryId],
    ) -> Result<ForeignDreamBegin, OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        if candidates
            .iter()
            .chain(std::iter::once(&source))
            .any(|id| self.session.memory_source_removed(*id))
        {
            return Err(OwnerSessionError::StaleDreamCut);
        }
        let activity = ForeignActivityCut::Rel {
            archive_version: self.session.archive.archive_version(),
            rel_turn: self.session.archive.rel_turn_count(),
        };
        let result = self.session.common.prepare_foreign_dream_begin(
            &mut self.container,
            principal,
            cohort,
            source,
            profile,
            candidates,
            activity,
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
    pub fn settle_foreign_dream(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
    ) -> Result<bool, OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let activity = ForeignActivityCut::Rel {
            archive_version: self.session.archive.archive_version(),
            rel_turn: self.session.archive.rel_turn_count(),
        };
        let Some(settlement) = self
            .session
            .common
            .prepare_foreign_dream_settlement(principal, cohort, source, activity)?
        else {
            return Ok(false);
        };
        let effects = self
            .session
            .common
            .foreign_memory
            .freshness_admission(&settlement, &self.session.freshness)
            .map_err(invalid)?;
        let result = (|| {
            self.container
                .append(&settlement.encode().map_err(invalid)?)?;
            self.container.sync()?;
            for effect in effects {
                self.session
                    .freshness
                    .ingest_payload(&effect)
                    .map_err(invalid)?;
            }
            self.session
                .common
                .foreign_memory
                .dreams
                .settlements
                .insert(source, settlement);
            Ok(true)
        })();
        match result {
            Ok(_) => self.session.writer_lease_proof = self.container.writer_lease_proof(),
            Err(_) => self.session.write_poisoned = true,
        };
        result
    }
}
impl PhyWriter {
    pub fn commit_foreign_dream_batch(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        cut: DreamBatchCut,
    ) -> Result<bool, OwnerSessionError> {
        self.common.foreign_memory.authorize_foreign_dream_batch(
            principal,
            cohort,
            &cut,
            &self.common.graph,
        )?;
        self.commit_dream_batch_after_foreign_fence(cut)
    }
    pub fn begin_foreign_dream(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
        profile: CompatibilityProfileId,
        candidates: &[MemoryId],
    ) -> Result<ForeignDreamBegin, OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let activity = ForeignActivityCut::Phy {
            settled_ordinal: self.common.dreams.settlement_count(),
        };
        let result = self.common.prepare_foreign_dream_begin(
            &mut self.container,
            principal,
            cohort,
            source,
            profile,
            candidates,
            activity,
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
    pub fn settle_foreign_dream(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
    ) -> Result<bool, OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let activity = ForeignActivityCut::Phy {
            settled_ordinal: self.common.dreams.settlement_count(),
        };
        let Some(settlement) = self
            .common
            .prepare_foreign_dream_settlement(principal, cohort, source, activity)?
        else {
            return Ok(false);
        };
        let result = (|| {
            self.container
                .append(&settlement.encode().map_err(invalid)?)?;
            self.container.sync()?;
            self.common
                .foreign_memory
                .dreams
                .settlements
                .insert(source, settlement);
            Ok(true)
        })();
        match result {
            Ok(_) => self.writer_lease_proof = self.container.writer_lease_proof(),
            Err(_) => self.poisoned = true,
        };
        result
    }
}
