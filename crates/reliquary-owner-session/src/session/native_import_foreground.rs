//! Owner-authenticated first-round barrier and native foreground receipt.
use super::*;
use crate::records::import::foreground::{
    ImportForegroundException, ImportForegroundNativeReceipt, ImportForegroundRound, Marker,
};
use reliquary_insomnia_store::InsomniaWorkState as State;

impl RelSession {
    pub fn native_import_foreground_round(&self, id: &str) -> Option<&ImportForegroundRound> {
        self.imports.foreground_round(id)
    }
    pub fn native_import_foreground_admitted(&self, id: &str) -> bool {
        self.imports.foreground_admitted(id)
    }
    pub fn native_import_foreground_ready(&self, id: &str) -> bool {
        self.imports.foreground_native_receipt(id).is_some()
            && !self.imports.foreground_finished(id)
    }
    pub fn native_import_foreground_receipt(
        &self,
        id: &str,
    ) -> Option<&ImportForegroundNativeReceipt> {
        self.imports.foreground_native_receipt(id)
    }
    pub fn native_import_background_suspended(&self, id: &str) -> bool {
        self.imports.foreground_suspended(id)
    }
    pub fn native_import_background_covered(&self, id: &str) -> usize {
        self.imports.foreground_background_covered(id)
    }
    pub fn native_import_background_ready(&self, id: &str) -> bool {
        self.imports.foreground_background_ready(id).is_some()
    }
    pub fn native_import_background_receipt(
        &self,
        id: &str,
    ) -> Option<&ImportForegroundNativeReceipt> {
        self.imports.foreground_background_receipt(id)
    }
    pub fn native_import_managed_ready(&self, id: &str) -> bool {
        self.open_native_import_id() == Some(id)
            && (self.native_import_foreground_ready(id) || self.native_import_background_ready(id))
    }
    pub fn native_import_foreground_finished(&self, id: &str) -> bool {
        self.imports.foreground_finished(id)
    }
    pub fn native_import_foreground_remaining(
        &self,
        id: &str,
        now: i64,
    ) -> Result<Vec<reliquary_archive::EpisodeId>, OwnerSessionError> {
        let round = self
            .imports
            .foreground_round(id)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        let attempts: std::collections::BTreeMap<_, _> = round.eligible.iter().copied().collect();
        let mut remaining = Vec::new();
        self.scoped_insomnia_status(Some(id), now, |s| {
            if attempts
                .get(&s.id.0)
                .is_some_and(|attempt| s.attempt_count <= *attempt)
                && s.due
                && !matches!(s.state, State::Complete | State::Held | State::Terminal)
            {
                remaining.push(s.id);
            }
        })?;
        Ok(remaining)
    }
}
impl RelWriter {
    fn import_foreground_receipt_digest(&self, id: &str) -> Result<[u8; 32], OwnerSessionError> {
        let start = self
            .session
            .imports
            .open_epoch()
            .filter(|s| s.import_id == id)
            .ok_or(OwnerSessionError::ManagementConflict)?;
        let key =
            decode_import_key(&start.import_key).ok_or(OwnerSessionError::ManagementConflict)?;
        self.session
            .native_import_receipt_digest(&key)
            .ok_or(OwnerSessionError::ManagementConflict)
    }
    fn write_foreground_marker(&mut self, record: Marker) -> Result<(), OwnerSessionError> {
        self.session
            .imports
            .check_foreground_marker(&record)
            .map_err(OwnerSessionError::Record)?;
        if let Err(e) = self
            .session
            .imports
            .append_foreground(&mut self.container, record)
        {
            self.session.write_poisoned = true;
            return Err(OwnerSessionError::Record(e));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        Ok(())
    }
    pub fn begin_native_import_foreground(
        &mut self,
        id: &str,
        now: i64,
    ) -> Result<(), OwnerSessionError> {
        self.ensure_import_scope(id)?;
        self.require_import_processing_order(id)?;
        if self.session.imports.foreground_round(id).is_some() {
            return Ok(());
        }
        let receipt_digest = self.import_foreground_receipt_digest(id)?;
        let mut eligible = Vec::new();
        self.session.scoped_insomnia_status(Some(id), now, |s| {
            if s.due {
                eligible.push((s.id.0, s.attempt_count));
            }
        })?;
        for (episode, _) in &eligible {
            self.validate_import_episode_identity(id, reliquary_archive::EpisodeId(*episode))?;
        }
        self.write_foreground_marker(Marker::Begin {
            owner: self.session.owner_id,
            round: ImportForegroundRound {
                import_id: id.to_owned(),
                receipt_digest,
                started_at_ns: now,
                eligible,
            },
        })
    }
    pub fn admit_native_import_foreground(
        &mut self,
        id: &str,
        now: i64,
    ) -> Result<bool, OwnerSessionError> {
        self.ensure_import_scope(id)?;
        self.require_import_processing_order(id)?;
        if self.session.imports.foreground_admitted(id) {
            return Ok(true);
        }
        let round = self
            .session
            .imports
            .foreground_round(id)
            .ok_or(OwnerSessionError::ManagementMissing)?;
        if self.import_foreground_receipt_digest(id)? != round.receipt_digest {
            return Err(OwnerSessionError::ManagementConflict);
        }
        let mut active = false;
        self.session.scoped_insomnia_status(Some(id), now, |s| {
            active |= s.state == State::Processing && !s.due;
        })?;
        if active
            || !self
                .session
                .native_import_foreground_remaining(id, now)?
                .is_empty()
        {
            return Ok(false);
        }
        self.write_foreground_marker(Marker::Admit {
            owner: self.session.owner_id,
            import_id: id.to_owned(),
        })?;
        Ok(true)
    }
    pub fn publish_native_import_foreground_ready(
        &mut self,
        id: &str,
        completed: [usize; 4],
    ) -> Result<ImportForegroundNativeReceipt, OwnerSessionError> {
        self.ensure_import_scope(id)?;
        if let Some(receipt) = self.session.native_import_foreground_receipt(id) {
            return Ok(receipt.clone());
        }
        self.validate_native_import_postprocessing(id)?;
        self.validate_foreground_local_coverage(id)?;
        let receipt = self.capture_native_foreground_receipt(id, completed)?;
        self.write_foreground_marker(Marker::Ready {
            owner: self.session.owner_id,
            receipt: receipt.clone(),
        })?;
        Ok(receipt)
    }
    fn validate_foreground_local_coverage(&self, id: &str) -> Result<(), OwnerSessionError> {
        let profile = self
            .session
            .native_import_processing_profile(id)?
            .ok_or(OwnerSessionError::ManagementEvidence)?;
        if !self
            .native_import_missing_memory_vectors(id, profile.id)?
            .is_empty()
            || self.native_import_memory_ids(id)?.iter().any(|memory| {
                !self.initial_dream_settled(&Self::native_import_dream_identity(id, *memory).0)
            })
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        Ok(())
    }
    fn capture_native_foreground_receipt(
        &self,
        id: &str,
        completed: [usize; 4],
    ) -> Result<ImportForegroundNativeReceipt, OwnerSessionError> {
        let mut exceptions = Vec::new();
        let (mut insomnia_completed, mut rel_memories, mut phy_memories, mut rejected) =
            (0, 0, 0, 0u64);
        self.session.scoped_insomnia_status(Some(id), 0, |s| {
            if s.state == State::Complete {
                insomnia_completed += 1;
                rel_memories += s.rel_memories;
                phy_memories += s.phy_memories;
                rejected += u64::from(s.rejected);
            } else {
                let (diagnostic_code, provider_status) =
                    safe_foreground_reason(s.last_error.as_deref());
                use sha2::{Digest, Sha256};
                exceptions.push(ImportForegroundException {
                    episode_id: s.id.0,
                    state: s.state,
                    attempt_count: s.attempt_count,
                    retry_after_ns: s.retry_after_ns,
                    saved_checkpoint: s.has_saved_checkpoint,
                    reason_digest: s
                        .last_error
                        .as_ref()
                        .map(|r| Sha256::digest(r.as_bytes()).into()),
                    diagnostic_code,
                    provider_status,
                });
            }
        })?;
        let receipt = ImportForegroundNativeReceipt {
            import_id: id.to_owned(),
            receipt_digest: self.import_foreground_receipt_digest(id)?,
            rel_turn: self.session.archive.rel_turn_count(),
            memory_version: self.session.common.memories.memory_version(),
            graph_version: self.session.common.graph.graph_version(),
            completed,
            insomnia_completed,
            rel_memories,
            phy_memories,
            rejected,
            exceptions,
        };
        Ok(receipt)
    }
    pub fn publish_native_import_background_ready(
        &mut self,
        id: &str,
        completed: [usize; 4],
    ) -> Result<ImportForegroundNativeReceipt, OwnerSessionError> {
        self.ensure_import_scope(id)?;
        self.validate_native_import_postprocessing(id)?;
        self.validate_foreground_local_coverage(id)?;
        if let Some(receipt) = self.session.imports.foreground_background_ready(id) {
            return Ok(receipt.clone());
        }
        let receipt = self.capture_native_foreground_receipt(id, completed)?;
        self.write_foreground_marker(Marker::BackgroundReady {
            owner: self.session.owner_id,
            receipt: receipt.clone(),
        })?;
        Ok(receipt)
    }
    pub fn finish_native_import_foreground(&mut self, id: &str) -> Result<(), OwnerSessionError> {
        if self.session.imports.foreground_finished(id) {
            return Ok(());
        }
        self.ensure_import_scope(id)?;
        self.write_foreground_marker(Marker::Finish {
            owner: self.session.owner_id,
            import_id: id.to_owned(),
        })
    }
    pub(in crate::session) fn resume_native_import_background(
        &mut self,
        id: &str,
    ) -> Result<(), OwnerSessionError> {
        if !self.session.imports.foreground_suspended(id) {
            return Ok(());
        }
        self.session.ensure_write_certain()?;
        if self.container.writer_lease_proof() != self.session.writer_lease_proof
            || self.session.writer_lease_proof.is_none()
        {
            return Err(OwnerSessionError::ManagementStale);
        }
        let record = Marker::Resume {
            owner: self.session.owner_id,
            import_id: id.to_owned(),
            memory_version: self.session.common.memories.memory_version(),
            graph_version: self.session.common.graph.graph_version(),
            vector_version: Some(self.session.generations.vector_version()),
        };
        self.write_foreground_marker(record)?;
        if self.session.native_import_background_ready(id)
            && let Err(error) = self.refresh_native_import_managed_background(id)
        {
            self.yield_native_import_background(id, false)?;
            return Err(error);
        }
        Ok(())
    }
    fn refresh_native_import_managed_background(
        &mut self,
        id: &str,
    ) -> Result<(), OwnerSessionError> {
        self.ensure_import_scope(id)?;
        self.validate_native_import_postprocessing(id)?;
        let prior = self
            .session
            .native_import_background_receipt(id)
            .or_else(|| self.session.native_import_foreground_receipt(id))
            .ok_or(OwnerSessionError::ManagementMissing)?
            .clone();
        let ids = self.native_import_memory_ids(id)?;
        let profile = self
            .session
            .native_import_processing_profile(id)?
            .ok_or(OwnerSessionError::ManagementEvidence)?;
        if !self
            .native_import_missing_memory_vectors(id, profile.id)?
            .is_empty()
            || ids.iter().any(|id2| {
                !self.initial_dream_settled(&Self::native_import_dream_identity(id, *id2).0)
            })
        {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        let receipt = self.capture_native_foreground_receipt(id, prior.completed)?;
        if receipt.insomnia_completed != prior.insomnia_completed {
            return Err(OwnerSessionError::ManagementEvidence);
        }
        self.write_foreground_marker(Marker::ReconcileManaged {
            owner: self.session.owner_id,
            receipt,
        })
    }
    pub fn resume_native_import_managed_background(
        &mut self,
        id: &str,
    ) -> Result<(), OwnerSessionError> {
        if self.session.native_import_background_suspended(id) {
            self.resume_native_import_background(id)?;
        }
        if self.session.native_import_managed_ready(id) {
            return Ok(());
        }
        if let Err(error) = self.refresh_native_import_managed_background(id) {
            self.yield_native_import_background(id, false)?;
            return Err(error);
        }
        Ok(())
    }
    pub fn yield_native_import_background(
        &mut self,
        id: &str,
        managed_complete: bool,
    ) -> Result<(), OwnerSessionError> {
        if self.session.imports.foreground_suspended(id) {
            return Ok(());
        }
        self.ensure_import_scope(id)?;
        self.write_foreground_marker(Marker::Yield {
            owner: self.session.owner_id,
            import_id: id.to_owned(),
            managed_complete,
        })
    }
    pub(in crate::session) fn ensure_foreground_insomnia_mutation(
        &self,
        id: &str,
    ) -> Result<(), OwnerSessionError> {
        if (self.session.imports.foreground_admitted(id)
            && !self.session.imports.foreground_finished(id))
            || self
                .session
                .imports
                .foreground_background_ready(id)
                .is_some()
        {
            return Err(OwnerSessionError::Record(
                "native import foreground cut is pinned until managed completion".into(),
            ));
        }
        Ok(())
    }
}

// A receipt must not expose arbitrary provider responses or imported content.
fn safe_foreground_reason(reason: Option<&str>) -> (Option<String>, Option<u16>) {
    let Some(reason) = reason else {
        return (None, None);
    };
    let reason = reason
        .strip_prefix(reliquary_insomnia_store::INSOMNIA_RETRY_EXHAUSTED)
        .and_then(|r| r.strip_prefix(": "))
        .unwrap_or(reason);
    let Some((code, status)) = reason
        .strip_prefix("insomnia_diagnostic:")
        .and_then(|r| r.split_once(':'))
    else {
        return (None, None);
    };
    if !matches!(
        code,
        "route_unconfigured"
            | "provider_rejected"
            | "local_inference_capacity_timeout"
            | "inference_transport"
            | "inference_connect"
            | "inference_send_timeout"
            | "inference_send"
            | "inference_read"
            | "inference_invalid_response"
            | "inference_invalid_envelope"
            | "insomnia_extraction_schema"
            | "insomnia_evidence_validation"
            | "insomnia_extraction_unclassified"
            | "inference_backpressure"
            | "processing_retry"
            | "stale_cut"
            | "writer_unavailable"
    ) {
        return (None, None);
    }
    match status.parse::<u16>() {
        Ok(0) => (Some(code.into()), None),
        Ok(n) if (100..=599).contains(&n) => (Some(code.into()), Some(n)),
        _ => (None, None),
    }
}
