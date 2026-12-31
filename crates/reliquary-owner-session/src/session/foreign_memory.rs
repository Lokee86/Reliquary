use super::*;
use crate::records::foreign_memory::{
    COHORT_MARKER, FOREIGN_AUTHORITY_KIND, ForeignActivityCut, ForeignCohortReceipt,
    ForeignCohortStatus, ForeignCohortVectorStatus, ForeignMemoryReceipt, ForeignOwnerScope,
    ForeignReceiptFrame, RECEIPT_MARKER,
};
use serde::{Deserialize, Serialize};
use std::io::Read;

#[derive(Default, Serialize, Deserialize)]
pub(super) struct ForeignMemoryHistory {
    #[serde(default)]
    pub(super) enabled: bool,
    receipts: BTreeMap<MemoryId, ForeignMemoryReceipt>,
    cohorts: BTreeMap<[u8; 32], ForeignCohortReceipt>,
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
        || body.starts_with(b"RELMCRT1")
        || body.starts_with(b"RELDRB01")
}

fn receipt_frame(prefix: &[u8]) -> bool {
    let body = reliquary_container::decode_publication(prefix)
        .ok()
        .flatten()
        .map_or(prefix, |e| e.body);
    body.starts_with(b"RELFMEM") || body.starts_with(b"RELFCOH")
}

impl ForeignMemoryHistory {
    fn check_cohort_membership_conflicts(
        &self,
        cohort: &ForeignCohortReceipt,
    ) -> Result<(), OwnerSessionError> {
        for id in cohort.member_ids() {
            let proposed = cohort
                .member_fingerprint(id)
                .ok_or(OwnerSessionError::ManagementEvidence)?;
            if self.cohorts.values().any(|existing| {
                existing
                    .member_fingerprint(id)
                    .is_some_and(|prior| prior != proposed)
            }) {
                return Err(OwnerSessionError::ManagementConflict);
            }
        }
        Ok(())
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
        archive_cuts: Option<&BTreeMap<u64, (u64, u64)>>,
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
                    || history.cohorts.insert(cohort.id(), cohort).is_some()
                {
                    return Err(invalid("wrong-owner or duplicate foreign cohort"));
                }
            } else if body.starts_with(b"RELFMEM") {
                if envelope.is_some() || !body.starts_with(RECEIPT_MARKER) {
                    return Err(invalid("invalid foreign receipt frame"));
                }
                let frame = ForeignReceiptFrame::decode(body).map_err(invalid)?;
                let receipt = frame.receipt;
                Self::validate_owner(container, &receipt)?;
                let cohort = history
                    .cohorts
                    .get(&frame.cohort)
                    .ok_or_else(|| invalid("foreign receipt lacks prior cohort"))?;
                if !cohort.contains(&receipt).map_err(invalid)?
                    || history
                        .receipts
                        .insert(receipt.memory_id(), receipt)
                        .is_some()
                {
                    return Err(invalid("foreign receipt conflicts with cohort membership"));
                }
            } else if body.starts_with(b"RELDRB01") {
                let batch = crate::records::dream_batch::DreamBatchRecord::decode(body)
                    .map_err(invalid)?
                    .ok_or_else(|| invalid("missing foreign-aware Dream batch"))?;
                validate_dream_authority(memories, &batch.request().map_err(invalid)?)?;
            } else if body.starts_with(b"RELMCRT1") && !foreign_ids.is_empty() {
                let record = reliquary_memory_core::decode_grouped_creation(body)?;
                if foreign_ids.contains(&record.id) {
                    let receipt = history
                        .receipts
                        .get(&record.id)
                        .ok_or_else(|| invalid("foreign Memory has no prior receipt"))?;
                    if !receipt.verifies_birth(&record).map_err(invalid)?
                        || !history.births.insert(record.id)
                    {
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
                let receipt = history
                    .receipts
                    .get(&id)
                    .ok_or_else(|| invalid("missing foreign birth receipt"))?;
                let (_, body) = memories.revision_projection(id, Some(1))?;
                let body = body.ok_or_else(|| invalid("foreign source body cannot be absent before provenance erasure is supported"))?;
                if !receipt.matches_body(&body.title, &body.content) {
                    return Err(invalid("foreign source body differs from its receipt"));
                }
                receipt.validate_spans(&body.content).map_err(invalid)?;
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
        self.cohorts.insert(cohort.id(), cohort);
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
            receipt_pending_birth,
            pending_classification_or_receipt: members - admitted_births - receipt_pending_birth,
            downstream_processing_implemented: false,
        })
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
                .contains("foreign provenance erasure")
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
        let later =
            ForeignCohortReceipt::prepare(OWNER, "operator", [7; 32], [8; 32], &[receipt.clone()])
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
