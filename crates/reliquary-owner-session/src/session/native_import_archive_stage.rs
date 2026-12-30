//! Archive-only closure does not settle any semantic work. The original
//! receipt and source activity cut survive; a later FIFO resume takes a
//! fresh semantic writer cut while keeping the exact source identity.
use super::*;
use crate::records::import::{ImportArchiveBoundary, ImportArchiveResume};

impl RelSession {
    pub fn native_import_ids(&self) -> Vec<String> {
        self.imports
            .statuses()
            .into_iter()
            .map(|status| match status {
                ImportEpochStatus::Open(start) | ImportEpochStatus::Completed { start, .. } => {
                    start.import_id
                }
            })
            .collect()
    }

    pub fn native_import_archive_closed(&self, id: &str) -> bool {
        self.imports.is_parked(id)
    }

    pub fn native_import_archive_close_cut(&self, id: &str) -> Option<u64> {
        self.imports
            .archive_boundary(id)
            .map(|boundary| boundary.activity_cut)
    }
}

impl RelWriter {
    /// Durably release the ingest lock after the accepted Archive receipt.
    /// Refuse a batch already admitted to any semantic processing.
    pub fn close_native_import_archive_stage(
        &mut self,
        id: &str,
    ) -> Result<bool, OwnerSessionError> {
        self.session.ensure_write_certain()?;
        if self.session.imports.is_parked(id) {
            return Ok(false);
        }
        self.ensure_import_scope(id)?;
        let start = self.session.imports.open_epoch().expect("scope checked");
        let key =
            decode_import_key(&start.import_key).ok_or(OwnerSessionError::ManagementConflict)?;
        let receipt = self.session.native_import_receipt(&key)?.ok_or_else(|| {
            OwnerSessionError::Record("archive close requires a committed source receipt".into())
        })?;
        let digest = receipt.receipt_digest;
        let mapped = ImportSourceMap::from_receipt(&receipt);
        let end = mapped
            .iter()
            .filter_map(|(conversation, node)| {
                self.session
                    .archive
                    .activity_position_for_turn(conversation, node)
            })
            .max()
            .ok_or_else(|| {
                OwnerSessionError::Record("archive close requires accepted source activity".into())
            })?;
        if end != self.session.archive.rel_turn_count() {
            return Err(OwnerSessionError::Record(
                "archive close requires the current accepted source cut".into(),
            ));
        }
        let mut pending_only = true;
        self.session.scoped_insomnia_status(Some(id), 0, |status| {
            pending_only &= status.state == reliquary_insomnia_store::InsomniaWorkState::Pending
                && self
                    .session
                    .insomnia
                    .work(WorkEpisodeId(status.id.0))
                    .is_some_and(|work| work.attempt_count == 0 && work.held_payload.is_none());
        })?;
        if !pending_only || self.session.imports.processing_binding(id).is_some() {
            return Err(OwnerSessionError::Record(
                "archive close is supported before semantic processing only".into(),
            ));
        }
        let boundary = ImportArchiveBoundary {
            import_id: id.into(),
            receipt_digest: digest,
            activity_cut: end,
        };
        // Validate before attempting the append: unsupported state is not an
        // uncertain owner write.
        self.session
            .imports
            .check_archive_close(&boundary)
            .map_err(OwnerSessionError::Record)?;
        if let Err(error) = self
            .session
            .imports
            .append_archive_close(&mut self.container, boundary)
        {
            self.session.write_poisoned = true;
            return Err(OwnerSessionError::Record(error));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        self.session.clear_active_import_source();
        Ok(true)
    }

    /// Reacquire the exclusive semantic writer for the oldest parked import.
    /// Call only under the authorized owner processing lease.
    pub(crate) fn resume_native_import_archive_stage(
        &mut self,
        id: &str,
    ) -> Result<(), OwnerSessionError> {
        if !self.session.imports.is_parked(id) {
            return Ok(());
        }
        self.session.ensure_write_certain()?;
        let lease = self.container.writer_lease_proof();
        if lease.is_none() || lease != self.session.writer_lease_proof {
            return Err(OwnerSessionError::ManagementStale);
        }
        let ImportEpochStatus::Open(start) = self
            .session
            .import_status(id)
            .ok_or(OwnerSessionError::ManagementMissing)?
        else {
            return Err(OwnerSessionError::ManagementConflict);
        };
        let boundary = self
            .session
            .imports
            .archive_boundary(id)
            .ok_or(OwnerSessionError::ManagementConflict)?;
        let key =
            decode_import_key(&start.import_key).ok_or(OwnerSessionError::ManagementConflict)?;
        if self.session.native_import_receipt_digest(&key) != Some(boundary.receipt_digest) {
            return Err(OwnerSessionError::ManagementConflict);
        }
        let resume = ImportArchiveResume {
            import_id: id.into(),
            memory_version: self.session.common.memories.memory_version(),
            graph_version: self.session.common.graph.graph_version(),
            vector_version: Some(self.session.generations.vector_version()),
        };
        self.session
            .imports
            .check_archive_resume(&resume)
            .map_err(OwnerSessionError::Record)?;
        if let Err(error) = self
            .session
            .imports
            .append_archive_resume(&mut self.container, resume)
        {
            self.session.write_poisoned = true;
            return Err(OwnerSessionError::Record(error));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        Ok(())
    }

    pub(crate) fn require_import_processing_order(
        &self,
        id: &str,
    ) -> Result<(), OwnerSessionError> {
        let Some(first) = self.session.imports.first_parked() else {
            return Ok(());
        };
        let earlier = self
            .session
            .imports
            .status(first)
            .and_then(|status| match status {
                ImportEpochStatus::Open(start) => Some(start.pre.archive_version),
                _ => None,
            });
        let selected = self
            .session
            .imports
            .status(id)
            .and_then(|status| match status {
                ImportEpochStatus::Open(start) => Some(start.pre.archive_version),
                _ => None,
            });
        if let (Some(earlier), Some(selected)) = (earlier, selected)
            && earlier < selected
        {
            return Err(OwnerSessionError::Record(
                "close this batch at the Archive stage, then resume the earlier archive-closed batch".into(),
            ));
        }
        Ok(())
    }
}
