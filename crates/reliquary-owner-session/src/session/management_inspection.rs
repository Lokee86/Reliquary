use super::super::dream_maintenance::active_for_dream;
use super::super::*;
use reliquary_memory_core::{MemoryBody, MemoryRecord};
use std::borrow::Cow;

/// Immutable owner-local projection. The stores and writer remain private.
pub struct ManagementRead<'a> {
    common: &'a CommonState,
    pub owner_id: [u8; 16],
    pub history_generation: [u8; 32],
    pub file_identity: (u64, u64),
    pub rel: Option<&'a RelSession>,
}

impl RelSession {
    pub fn management_read(&self) -> ManagementRead<'_> {
        ManagementRead {
            common: &self.common,
            owner_id: self.owner_id,
            history_generation: self.history_generation,
            file_identity: self.container_file_identity,
            rel: Some(self),
        }
    }
}

impl ManagementRead<'_> {
    /// Exact prior membership, including cohorts interrupted before birth.
    pub fn foreign_member_cohort(
        &self,
        id: MemoryId,
    ) -> Option<&crate::records::foreign_memory::ForeignCohortReceipt> {
        self.common.foreign_memory.member_cohort(id)
    }
    /// Recover the body of an admitted foreign birth without depending on
    /// a later export page. Pending/missing or retired bodies are never invented.
    pub fn foreign_retained_admission(
        &self,
        id: MemoryId,
    ) -> Result<
        Option<(crate::records::foreign_memory::ForeignMemoryReceipt, String)>,
        OwnerSessionError,
    > {
        let Some(receipt) = self.common.foreign_memory.receipt(id) else {
            return Ok(None);
        };
        if self
            .common
            .memories
            .terminal_at_cut(id, self.common.memories.memory_version())
            .is_some()
        {
            return Err(OwnerSessionError::ManagementConflict);
        }
        if self.common.memories.revision_record(id, Some(1)).is_err() {
            return Ok(None);
        }
        let (_, body) = self.common.memories.revision_projection(id, Some(1))?;
        let body = body.ok_or(OwnerSessionError::ManagementMissing)?;
        if !receipt.matches_body(&body.title, &body.content) {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        Ok(Some((receipt.clone(), body.content.clone())))
    }
    pub fn foreign_admission_enabled(&self) -> bool {
        self.common.foreign_memory.enabled
    }
    pub fn foreign_entity_coverage(
        &self,
        id: MemoryId,
    ) -> Option<&crate::records::foreign_memory::ForeignEntityCoverageRequest> {
        self.common.foreign_memory.foreign_entity_coverage(id)
    }
    pub fn foreign_audit_capture(
        &self,
        cohort: [u8; 32],
    ) -> Result<crate::records::foreign_memory::ForeignAuditCapture, OwnerSessionError> {
        self.common.foreign_memory.audit_capture(
            cohort,
            &self.common.memories,
            self.common.memories.memory_version(),
            self.common.graph.graph_version(),
        )
    }
    pub fn foreign_audit_receipt(
        &self,
        cohort: [u8; 32],
        kind: crate::records::foreign_memory::ForeignAuditKind,
    ) -> Option<&crate::records::foreign_memory::ForeignAuditReceipt> {
        self.common.foreign_memory.audit_receipt(cohort, kind)
    }
    /// Foreign-only inspection, not native direct evidence.
    pub fn foreign_audit_body(
        &self,
        source: &crate::records::foreign_memory::ForeignAuditSource,
    ) -> Result<MemoryBody, OwnerSessionError> {
        let receipt = self
            .common
            .foreign_memory
            .receipt(source.memory.id)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if receipt.digest().map_err(OwnerSessionError::Record)? != source.receipt_digest {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        let (record, body) = self
            .common
            .memories
            .revision_projection(source.memory.id, Some(source.memory.revision))?;
        if record.body_id != source.memory.body_id
            || record.authority_kind != crate::records::foreign_memory::FOREIGN_AUTHORITY_KIND
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        Ok(body
            .ok_or(OwnerSessionError::ManagementMissing)?
            .into_owned())
    }

    pub fn foreign_cohort_status(
        &self,
        id: [u8; 32],
    ) -> Option<crate::records::foreign_memory::ForeignCohortStatus> {
        self.common.foreign_memory.status(id)
    }
    pub fn foreign_cohort_vector_status(
        &self,
        id: [u8; 32],
        profile: CompatibilityProfileId,
    ) -> Result<crate::records::foreign_memory::ForeignCohortVectorStatus, OwnerSessionError> {
        self.common.foreign_vector_status(id, profile)
    }
    pub fn foreign_dream_stage_status(
        &self,
        cohort: [u8; 32],
    ) -> Result<crate::records::foreign_memory::ForeignDreamStageStatus, OwnerSessionError> {
        self.common.foreign_memory.foreign_dream_status(cohort)
    }
    pub fn foreign_dream_begin(
        &self,
        id: MemoryId,
    ) -> Option<&crate::records::foreign_memory::ForeignDreamBegin> {
        self.common.foreign_memory.foreign_dream_begin(id)
    }
    pub fn foreign_dream_settled(&self, id: MemoryId) -> bool {
        self.common.foreign_memory.foreign_dream_settled(id)
    }
    pub fn foreign_dream_candidate_ready(&self, id: MemoryId) -> bool {
        self.common
            .memories
            .revision_record(id, None)
            .is_ok_and(|record| {
                self.common
                    .foreign_memory
                    .foreign_dream_candidate_ready(record)
            })
    }
    pub fn foreign_entity_stage_status(
        &self,
        cohort: [u8; 32],
    ) -> Result<crate::records::foreign_memory::ForeignEntityStageStatus, OwnerSessionError> {
        self.common
            .foreign_memory
            .foreign_entity_stage_status(cohort)
    }
    pub fn foreign_entity_mapping(
        &self,
        memory: MemoryId,
        source_id: &str,
        span: [u32; 2],
    ) -> Result<Option<crate::records::foreign_memory::ForeignEntityMapping>, OwnerSessionError>
    {
        let receipt = self
            .common
            .foreign_memory
            .receipt(memory)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        self.common.foreign_memory.foreign_entity_mapping(
            receipt,
            source_id,
            span,
            &self.common.perception,
        )
    }
    pub fn foreign_entity_resume(
        &self,
        key: MemoryEntityMentionKey,
        cohort: [u8; 32],
        source_entity_id: Option<String>,
    ) -> Result<Option<crate::records::foreign_memory::ForeignEntityRequest>, OwnerSessionError>
    {
        self.common.foreign_memory.foreign_entity_resume(
            key,
            cohort,
            source_entity_id,
            &self.common.memories,
        )
    }
    pub fn foreign_memory_receipt(
        &self,
        id: MemoryId,
    ) -> Option<&crate::records::foreign_memory::ForeignMemoryReceipt> {
        self.common.foreign_memory.receipt(id)
    }
    pub fn fixed_dream_capture(&self) -> Option<&FixedDreamCapture> {
        self.common.dream_pairs.fixed.as_ref()
    }

    pub fn dream_source_withdrawn(&self, source: MemoryId) -> bool {
        !self.memory_is_readable(source)
            || self.memory_record(source, None).is_ok_and(|record| {
                super::fixed_dream::externally_archived(self.common, source, record)
            })
    }
}

impl PhySession {
    pub fn management_read(&self) -> ManagementRead<'_> {
        ManagementRead {
            common: &self.common,
            owner_id: self.owner_id,
            history_generation: self.history_generation,
            file_identity: self.container_file_identity,
            rel: None,
        }
    }
}

impl PhyWriter {
    pub fn management_read(&self) -> Result<ManagementRead<'_>, OwnerSessionError> {
        if self.poisoned {
            return Err(OwnerSessionError::Record(
                "PHY writer requires reopen".into(),
            ));
        }
        Ok(ManagementRead {
            common: &self.common,
            owner_id: self.owner_id,
            history_generation: self.history_generation,
            file_identity: self.container_file_identity,
            rel: None,
        })
    }
}

impl<'a> ManagementRead<'a> {
    /// Open the renderer's bounded semantic graph view at this read's exact owner cut.
    pub fn semantic_graph_snapshot(&self) -> super::SemanticGraphSnapshot<'_> {
        self.make_semantic_graph_snapshot()
    }

    pub(in crate::session) fn into_semantic_graph_snapshot(
        self,
    ) -> super::SemanticGraphSnapshot<'a> {
        self.make_semantic_graph_snapshot()
    }

    fn make_semantic_graph_snapshot(&self) -> super::SemanticGraphSnapshot<'a> {
        let (memory, perception, relationship, graph) = self.versions();
        let community = self.community().map(|snapshot| snapshot.generation);
        super::SemanticGraphSnapshot {
            common: self.common,
            rel: self.rel,
            cut: super::SemanticGraphCut {
                owner_id: self.owner_id,
                generation: self.history_generation,
                archive: self.rel.map(|rel| rel.archive_version()),
                memory,
                perception,
                relationship,
                graph,
                community,
            },
        }
    }

    /// Exact first-cycle identity and settlement, including manually started passes.
    pub fn first_dream_pass(&self, source: MemoryId) -> Option<(&str, bool)> {
        self.common.dreams.first_pass(source)
    }

    /// Component facts are derived from the active index, not carried in a
    /// relation publication. Preserve REL source-removal visibility.
    pub fn dream_duplicate_members(
        &self,
        seed: MemoryId,
    ) -> impl Iterator<Item = Result<&MemoryRecord, OwnerSessionError>> + '_ {
        let eligibility = |id| {
            !self
                .rel
                .is_some_and(|rel| rel.memory_source_removed(MemoryId(id)))
        };
        self.common
            .graph
            .eligible_duplicate_members(seed.0, eligibility)
            .into_iter()
            .map(|id| {
                self.common
                    .memories
                    .record_at_cut(MemoryId(id), self.common.memories.memory_version())
                    .ok_or(OwnerSessionError::StaleDreamCut)
            })
    }

    pub fn dream_maintenance_memory(&self, id: MemoryId) -> Option<DreamMaintenanceMemory> {
        let record = self.common.memories.revision_record(id, None).ok()?;
        if !active_for_dream(record)
            || !self.common.memories.current_body_available(id)
            || self
                .rel
                .is_some_and(|rel| !rel.source_eligibility().allows(record))
            || self
                .first_dream_pass(id)
                .is_some_and(|(_, settled)| !settled)
        {
            return None;
        }
        let source_time_ns = self
            .rel
            .and_then(|rel| dream_source_time(rel, record))
            .or(record.source_time_ns);
        Some(DreamMaintenanceMemory {
            id,
            source_time_ns,
            clock: self.common.dream_pairs.maintenance_clock(id),
        })
    }

    pub fn dream_maintenance_page(
        &self,
        after: Option<MemoryId>,
    ) -> (Vec<DreamMaintenanceMemory>, Option<MemoryId>) {
        use std::ops::Bound::{Excluded, Unbounded};
        let mut cursor = None;
        let rows = self
            .common
            .dream_read_index
            .active
            .range((after.map_or(Unbounded, Excluded), Unbounded))
            .take(dream_pairs::maintenance::PAGE)
            .filter_map(|&id| {
                cursor = Some(id);
                self.dream_maintenance_memory(id)
            })
            .collect();
        (rows, cursor)
    }

    pub fn pending_dream_maintenance(&self) -> Option<PendingDreamMaintenance> {
        self.common.dream_pairs.pending_maintenance()
    }

    pub fn dream_reference_postings(&self, reference: &str) -> Vec<MemoryId> {
        self.common
            .dream_read_index
            .terms
            .get(&reference.to_ascii_lowercase())
            .into_iter()
            .flatten()
            .take(5)
            .copied()
            .collect()
    }

    pub fn small_dream_maintenance_cohort(&self) -> Option<impl Iterator<Item = MemoryId> + '_> {
        let active = &self.common.dream_read_index.active;
        (active.len() <= dream_pairs::maintenance::PAGE).then(|| {
            active
                .iter()
                .copied()
                .filter(|id| self.dream_maintenance_memory(*id).is_some())
        })
    }

    pub fn mention(&self, key: MemoryEntityMentionKey) -> Option<&MemoryEntityResolution> {
        (!self
            .rel
            .is_some_and(|rel| rel.memory_source_removed(MemoryId(key.memory_id))))
        .then(|| self.common.perception.mention(key))
        .flatten()
    }

    pub fn versions(&self) -> (u64, u64, u64, u64) {
        (
            self.common.memories.memory_version(),
            self.common.perception.version(),
            self.common.perception.relationship_version(),
            self.common.graph.graph_version(),
        )
    }

    pub fn memory_count(&self) -> usize {
        self.common.memories.retained_count()
    }

    pub fn memory_ids(&self, after: Option<MemoryId>, limit: usize) -> Vec<MemoryId> {
        self.common.memories.memory_ids_page(after, limit.min(128))
    }

    pub fn memory_ids_from_offset(&self, offset: usize, limit: usize) -> Vec<MemoryId> {
        self.common
            .memories
            .memory_ids()
            .skip(offset)
            .take(limit.min(128))
            .collect()
    }

    pub fn memory_revision_records(&self, id: MemoryId, cut: u64) -> Option<&[MemoryRecord]> {
        self.common.memories.revision_records_at_cut(id, cut)
    }

    pub fn memory_projection(
        &self,
        id: MemoryId,
        revision: Option<u64>,
    ) -> Result<(&MemoryRecord, Option<Cow<'_, MemoryBody>>), MemoryError> {
        let record = self.common.memories.revision_record(id, revision)?;
        if self
            .rel
            .is_some_and(|rel| !rel.source_eligibility().allows(record))
        {
            return Ok((record, None));
        }
        self.common.memories.revision_projection(id, revision)
    }

    pub fn memory_record(
        &self,
        id: MemoryId,
        revision: Option<u64>,
    ) -> Result<&MemoryRecord, MemoryError> {
        self.common.memories.revision_record(id, revision)
    }

    pub fn memory_routing_metadata(
        &self,
        id: MemoryId,
    ) -> Option<&reliquary_memory_core::MemoryRoutingMetadata> {
        self.memory_is_source_eligible(id)
            .then(|| self.common.memories.routing_metadata(id))
            .flatten()
    }

    /// Read the current score for an admitted, unarchived REL Memory.
    pub fn active_memory_freshness(&self, id: MemoryId) -> Result<Option<i16>, OwnerSessionError> {
        let Some(rel) = self.rel else {
            return Ok(None);
        };
        let Some(record) = self.common.memories.record_at_cut(id, rel.memory_version()) else {
            return Ok(None);
        };
        if record.archived
            || record.superseded_by.is_some()
            || !rel.source_eligibility().allows(record)
        {
            return Ok(None);
        }
        let id = FreshnessMemoryId(id.0);
        let cut = rel.freshness.cut_through_turn(rel.rel_turn_count());
        let records = rel
            .freshness
            .records_for_memories_at(&cut, [id])
            .map_err(OwnerSessionError::Record)?;
        Ok(records
            .get(&id)
            .filter(|record| record.admitted_at_turn.is_some())
            .map(|record| record.score))
    }

    pub fn memory_terminal(&self, id: MemoryId, cut: u64) -> Option<TerminalTombstone> {
        self.common.memories.terminal_at_cut(id, cut).or_else(|| {
            let record = self.common.memories.record_at_cut(id, cut)?;
            self.rel
                .is_some_and(|rel| !rel.source_eligibility().allows(record))
                .then_some(TerminalTombstone {
                    revision: record.revision,
                    memory_version: record.memory_version,
                })
        })
    }

    pub fn memory_is_readable(&self, id: MemoryId) -> bool {
        self.memory_is_source_eligible(id) && self.common.memories.current_body_available(id)
    }

    pub fn memory_is_source_eligible(&self, id: MemoryId) -> bool {
        !self.rel.is_some_and(|rel| rel.memory_source_removed(id))
    }

    pub fn entities(&self) -> impl Iterator<Item = &Entity> {
        self.common.perception.entities().filter(|entity| {
            self.rel
                .is_none_or(|rel| rel.entity_source_eligible(entity.id))
        })
    }

    pub fn entity(&self, id: EntityId) -> Option<&Entity> {
        self.common
            .perception
            .entity(id)
            .filter(|_| self.rel.is_none_or(|rel| rel.entity_source_eligible(id)))
    }

    pub fn entity_terminal(&self, id: EntityId) -> bool {
        self.common.perception.entity_tombstone(id).is_some()
    }

    pub fn relationships(&self) -> impl Iterator<Item = &Relationship> {
        self.common
            .perception
            .relationships()
            .filter(|relationship| {
                self.rel
                    .is_none_or(|rel| rel.relationship_source_eligible(relationship))
            })
    }

    pub fn relationship(&self, id: RelationshipId) -> Option<&Relationship> {
        self.common
            .perception
            .relationship(id)
            .filter(|relationship| {
                self.rel
                    .is_none_or(|rel| rel.relationship_source_eligible(relationship))
            })
    }

    pub fn relationship_terminal(&self, id: RelationshipId) -> bool {
        self.common.perception.relationship_tombstone(id).is_some()
    }

    pub fn incident_relations(&self, node: NodeRef) -> impl Iterator<Item = &Relation> {
        self.common
            .graph
            .incident_relations(node)
            .filter(|relation| {
                self.rel
                    .is_none_or(|rel| rel.relation_source_eligible(relation))
            })
    }

    pub fn active_relations(&self) -> impl Iterator<Item = &Relation> {
        self.common.graph.active_relations().filter(|relation| {
            self.rel
                .is_none_or(|rel| rel.relation_source_eligible(relation))
        })
    }

    pub fn relation_state_count(&self) -> usize {
        self.common.graph.relation_state_count()
    }

    pub fn relation(
        &self,
        source: NodeRef,
        target: NodeRef,
        kind: reliquary_graph::RelationKind,
    ) -> Option<&Relation> {
        self.common
            .graph
            .relation(source, target, kind)
            .filter(|relation| {
                self.rel
                    .is_none_or(|rel| rel.relation_source_eligible(relation))
            })
    }

    pub fn community(&self) -> Option<&CommunitySnapshot> {
        self.rel.map_or_else(
            || self.common.communities.current(),
            RelSession::eligible_community_snapshot,
        )
    }

    pub fn community_name(&self, id: reliquary_graph::CommunityId) -> Option<&str> {
        if self
            .rel
            .is_some_and(|rel| rel.archive_source_removal_version() != 0)
        {
            self.community()?
                .communities
                .iter()
                .find(|group| group.id == id)?;
        }
        self.common.communities.user_name(id)
    }

    pub fn community_rename_receipt(
        &self,
        key: &[u8; 32],
    ) -> Option<&reliquary_graph::CommunityRenameReceipt> {
        self.common.communities.rename_receipt(key)
    }
}

fn dream_source_time(rel: &RelSession, record: &MemoryRecord) -> Option<i64> {
    let archive = &rel.archive;
    let episode = record
        .source_episode_id
        .and_then(|id| archive.episode(reliquary_archive::EpisodeId(id)));
    record
        .content_source_conversation_id
        .as_deref()
        .zip(record.content_source_node_id.as_deref())
        .and_then(|(conversation, node)| archive.node(conversation, node))
        .or_else(|| archive.node(&episode?.conversation_id, record.source_node_id.as_deref()?))
        .map(|node| node.timestamp_ns)
        .or_else(|| episode.map(|episode| episode.source_through_ns))
}
