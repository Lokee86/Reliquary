//! Separate foreign observations and topic points. Never native audit evidence.
use super::*;
use crate::records::foreign_memory::{
    ForeignAuditCapture, ForeignAuditCitation, ForeignAuditField, ForeignAuditKind,
    ForeignAuditReceipt, ForeignAuditSource,
};

impl ForeignMemoryHistory {
    pub(in crate::session) fn audit_capture(
        &self,
        cohort: [u8; 32],
        memories: &MemoryStore,
        memory_version: u64,
        graph_version: u64,
    ) -> Result<ForeignAuditCapture, OwnerSessionError> {
        let scope = self
            .cohorts
            .get(&cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let mut sources = Vec::new();
        for id in scope.member_ids() {
            if sources.len() == 125 {
                return Err(invalid("foreign audit cohort exceeds supported bound"));
            }
            if !self.foreign_dream_settled(id)
                || memories.terminal_at_cut(id, memory_version).is_some()
            {
                return Err(invalid("foreign audit requires settled live cohort"));
            }
            let receipt = self
                .receipts
                .get(&id)
                .ok_or(OwnerSessionError::ManagementMissing)?;
            if !scope.contains(receipt).map_err(invalid)? {
                return Err(OwnerSessionError::ManagementEvidence);
            }
            let record = memories
                .revision_records_at_cut(id, memory_version)
                .and_then(|r| r.last())
                .ok_or(OwnerSessionError::ManagementMissing)?;
            if record.authority_kind != FOREIGN_AUTHORITY_KIND {
                return Err(OwnerSessionError::ManagementEvidence);
            }
            let (_, body) = memories.revision_projection(id, Some(record.revision))?;
            let body = body.ok_or(OwnerSessionError::ManagementMissing)?;
            sources.push(ForeignAuditSource {
                memory: crate::DreamMemoryCut {
                    id,
                    revision: record.revision,
                    body_id: record.body_id,
                },
                receipt_digest: receipt.digest().map_err(invalid)?,
                archived: record.archived,
                title_bytes: u32::try_from(body.title.len())
                    .map_err(|_| invalid("foreign audit title too long"))?,
                content_bytes: u32::try_from(body.content.len())
                    .map_err(|_| invalid("foreign audit body too long"))?,
            });
        }
        Ok(ForeignAuditCapture {
            owner: scope.owner(),
            cohort,
            scope: scope.scope(),
            memory_version,
            graph_version,
            sources,
        })
    }

    pub(in crate::session) fn audit_receipt(
        &self,
        cohort: [u8; 32],
        kind: ForeignAuditKind,
    ) -> Option<&ForeignAuditReceipt> {
        self.audits.get(&(cohort, kind))
    }

    fn check_citation(
        &self,
        capture: &ForeignAuditCapture,
        citation: &ForeignAuditCitation,
        memories: &MemoryStore,
    ) -> Result<(), OwnerSessionError> {
        let source = capture
            .sources
            .iter()
            .find(|s| {
                !s.archived
                    && s.memory.id == citation.memory
                    && s.memory.revision == citation.revision
                    && s.memory.body_id == citation.body
                    && s.receipt_digest == citation.receipt_digest
            })
            .ok_or(OwnerSessionError::ManagementEvidence)?;
        let (_, body) = memories.revision_projection(citation.memory, Some(citation.revision))?;
        let body = body.ok_or(OwnerSessionError::ManagementMissing)?;
        let text = match citation.field {
            ForeignAuditField::Title => &body.title,
            ForeignAuditField::Content => &body.content,
        };
        if citation.span[0] >= citation.span[1]
            || text
                .get(citation.span[0] as usize..citation.span[1] as usize)
                .is_none()
            || citation.span[1]
                > match citation.field {
                    ForeignAuditField::Title => source.title_bytes,
                    ForeignAuditField::Content => source.content_bytes,
                }
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        Ok(())
    }

    fn validate_audit(
        &self,
        receipt: &ForeignAuditReceipt,
        memories: &MemoryStore,
        memory_version: u64,
        graph_version: u64,
    ) -> Result<(), OwnerSessionError> {
        receipt.encode().map_err(invalid)?;
        if !self.enabled
            || receipt.capture
                != self.audit_capture(
                    receipt.capture.cohort,
                    memories,
                    memory_version,
                    graph_version,
                )?
        {
            return Err(OwnerSessionError::ManagementStale);
        }
        for cite in &receipt.exposure {
            self.check_citation(&receipt.capture, cite, memories)?;
        }
        for source in receipt.capture.sources.iter().filter(|s| !s.archived) {
            for (field, len) in [
                (ForeignAuditField::Title, source.title_bytes),
                (ForeignAuditField::Content, source.content_bytes),
            ] {
                let mut spans: Vec<_> = receipt
                    .exposure
                    .iter()
                    .filter(|c| c.memory == source.memory.id && c.field == field)
                    .map(|c| c.span)
                    .collect();
                spans.sort_unstable();
                let mut through = 0;
                for [start, end] in spans {
                    if start > through {
                        return Err(invalid("foreign audit missing source exposure"));
                    }
                    through = through.max(end);
                }
                if through != len {
                    return Err(invalid("foreign audit incomplete source exposure"));
                }
            }
        }
        for output in &receipt.outputs {
            for cite in &output.citations {
                self.check_citation(&receipt.capture, cite, memories)?;
                if !receipt.exposure.iter().any(|e| {
                    e.memory == cite.memory
                        && e.field == cite.field
                        && e.span[0] <= cite.span[0]
                        && e.span[1] >= cite.span[1]
                }) {
                    return Err(invalid("foreign audit output cites unexposed source"));
                }
            }
        }
        Ok(())
    }

    pub(super) fn replay_audit(
        &mut self,
        receipt: ForeignAuditReceipt,
        memories: &MemoryStore,
        memory_version: u64,
        graph_version: u64,
    ) -> Result<(), OwnerSessionError> {
        self.validate_audit(&receipt, memories, memory_version, graph_version)?;
        if self
            .audits
            .insert((receipt.capture.cohort, receipt.kind), receipt)
            .is_some()
        {
            return Err(invalid("duplicate foreign audit receipt"));
        }
        Ok(())
    }

    fn commit_audit(
        &mut self,
        container: &mut Container,
        memories: &MemoryStore,
        graph_version: u64,
        principal: &str,
        receipt: ForeignAuditReceipt,
    ) -> Result<bool, OwnerSessionError> {
        let cohort = self
            .cohorts
            .get(&receipt.capture.cohort)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if cohort.principal() != principal || cohort.owner() != container.owner_id() {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        if let Some(previous) = self.audit_receipt(receipt.capture.cohort, receipt.kind) {
            return if previous == &receipt {
                Ok(false)
            } else {
                Err(OwnerSessionError::ManagementConflict)
            };
        }
        self.validate_audit(&receipt, memories, memories.memory_version(), graph_version)?;
        container.append(&receipt.encode().map_err(invalid)?)?;
        container.sync()?;
        self.audits
            .insert((receipt.capture.cohort, receipt.kind), receipt);
        Ok(true)
    }
}
impl RelWriter {
    pub fn commit_foreign_audit(
        &mut self,
        principal: &str,
        receipt: ForeignAuditReceipt,
    ) -> Result<bool, OwnerSessionError> {
        self.ensure_write_ready()?;
        let before = self.container.writer_lease_proof();
        if before.is_none() || before != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let result = self.session.common.foreign_memory.commit_audit(
            &mut self.container,
            &self.session.common.memories,
            self.session.common.graph.graph_version(),
            principal,
            receipt,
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
}
impl PhyWriter {
    pub fn commit_foreign_audit(
        &mut self,
        principal: &str,
        receipt: ForeignAuditReceipt,
    ) -> Result<bool, OwnerSessionError> {
        let before = self.container.writer_lease_proof();
        if self.poisoned || before.is_none() || before != self.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let result = self.common.foreign_memory.commit_audit(
            &mut self.container,
            &self.common.memories,
            self.common.graph.graph_version(),
            principal,
            receipt,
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
}
