//! Named owner operations for a resumable native-import processing plan.
use super::*;
use crate::records::ImportProcessingBinding;

impl RelWriter {
    /// Record the initial processing plan before claims or provider calls.
    /// Resumes use the current model routes. The authorized destination and
    /// embedding profile keep their existing bindings.
    pub fn bind_native_import_processing(
        &mut self,
        import_id: &str,
        initial_policy: [u8; 32],
        destination: Option<[u8; 16]>,
    ) -> Result<(), OwnerSessionError> {
        self.session
            .validate_copied_import_destination(import_id, destination)?;
        self.resume_native_import_background(import_id)?;
        self.resume_native_import_archive_stage(import_id)?;
        self.require_import_processing_order(import_id)?;
        if let Some(previous) = self.session.imports.processing_binding(import_id) {
            if previous.destination == destination {
                return Ok(());
            }
            if previous.destination.is_some() || previous.profile.is_some() {
                return Err(OwnerSessionError::ManagementConflict);
            }
            return self.record_import_processing_binding(
                import_id,
                ImportProcessingBinding {
                    destination,
                    ..previous
                },
            );
        }
        if matches!(
            self.session.import_status(import_id),
            Some(ImportEpochStatus::Completed { .. })
        ) || self
            .session
            .has_native_import_historical_freshness(import_id)
        {
            // Completed or sealed imports written before this marker retain
            // their original receipt and Freshness prefix.
            return Ok(());
        }
        self.record_import_processing_binding(
            import_id,
            ImportProcessingBinding {
                policy: initial_policy,
                destination,
                profile: None,
            },
        )
    }

    pub fn bind_native_import_profile(
        &mut self,
        import_id: &str,
        profile: CompatibilityProfileId,
    ) -> Result<(), OwnerSessionError> {
        let Some(binding) = self.session.imports.processing_binding(import_id) else {
            return Ok(());
        };
        match binding.profile {
            Some(current) if current == profile.0 => Ok(()),
            Some(_) => Err(OwnerSessionError::ManagementConflict),
            None => self.record_import_processing_binding(
                import_id,
                ImportProcessingBinding {
                    profile: Some(profile.0),
                    ..binding
                },
            ),
        }
    }

    pub fn require_native_import_profile(
        &self,
        import_id: &str,
        profile: CompatibilityProfileId,
    ) -> Result<(), OwnerSessionError> {
        if self
            .session
            .imports
            .processing_binding(import_id)
            .is_some_and(|binding| binding.profile != Some(profile.0))
        {
            return Err(OwnerSessionError::ManagementConflict);
        }
        Ok(())
    }

    pub(crate) fn record_import_processing_binding(
        &mut self,
        import_id: &str,
        binding: ImportProcessingBinding,
    ) -> Result<(), OwnerSessionError> {
        self.ensure_import_scope(import_id)?;
        let start = self
            .session
            .imports
            .open_epoch()
            .expect("validated open epoch");
        if super::decode_import_key(&start.import_key)
            .and_then(|key| self.session.native_import_receipt_digest(&key))
            .is_none()
        {
            return Err(OwnerSessionError::Record(
                "processing requires the accepted Archive import receipt".into(),
            ));
        }
        if let Err(error) =
            self.session
                .imports
                .append_processing_binding(&mut self.container, import_id, binding)
        {
            self.session.write_poisoned = true;
            return Err(OwnerSessionError::Record(error));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        Ok(())
    }
}

impl RelSession {
    /// Copied sources can only use the PHY recorded in their Archive receipt.
    /// Native file imports retain their existing operator-selected destination.
    /// Returns true when an automatic copied-source PHY is bound.
    /// Destination bound to the actual named import, even if its tail is parked.
    pub fn native_import_processing_destination(&self, id: &str) -> Option<[u8; 16]> {
        self.imports
            .processing_binding(id)
            .and_then(|binding| binding.destination)
    }
    pub fn validate_copied_import_destination(
        &self,
        import_id: &str,
        destination: Option<[u8; 16]>,
    ) -> Result<bool, OwnerSessionError> {
        let Some(expected) = self.copied_import_destination(import_id)? else {
            return Ok(false);
        };
        if destination != expected {
            return Err(OwnerSessionError::ManagementConflict);
        }
        Ok(expected.is_some())
    }

    pub fn copied_import_destination(
        &self,
        import_id: &str,
    ) -> Result<Option<Option<[u8; 16]>>, OwnerSessionError> {
        let Some(ImportEpochStatus::Open(start) | ImportEpochStatus::Completed { start, .. }) =
            self.import_status(import_id)
        else {
            return Err(OwnerSessionError::ManagementMissing);
        };
        if start.source_format != reliquary_archive::HERMES_COPIED_SOURCE_FORMAT {
            return Ok(None);
        }
        let key = super::decode_import_key(&start.import_key)
            .ok_or(OwnerSessionError::ManagementConflict)?;
        let receipt = self
            .native_import_receipt(&key)?
            .ok_or(OwnerSessionError::ManagementConflict)?;
        Ok(Some(receipt.copied_source_phy))
    }

    /// Content-free candidate IDs for the exact canonical copied namespace.
    /// Active native work owns the REL; otherwise the supervisor may inspect
    /// every parked semantic tail and its independently persisted lifecycle
    /// journal. Completed native epochs can still have pending managed work.
    pub fn accepted_copied_import_ids(&self, namespace: &str) -> Vec<String> {
        let same_source = |start: &crate::records::ImportStart| {
            start.source_format == reliquary_archive::HERMES_COPIED_SOURCE_FORMAT
                && start.source_namespace == namespace
        };
        if let Some(active) = self.imports.open_epoch() {
            return same_source(active)
                .then(|| active.import_id.clone())
                .into_iter()
                .collect();
        }
        let mut candidates = self
            .imports
            .statuses()
            .into_iter()
            .filter_map(|status| {
                let start = match status {
                    ImportEpochStatus::Open(start)
                        if self.imports.foreground_suspended(&start.import_id) =>
                    {
                        start
                    }
                    ImportEpochStatus::Completed { start, .. } => start,
                    _ => return None,
                };
                same_source(&start).then_some(start)
            })
            .collect::<Vec<_>>();
        candidates.sort_by_key(|start| (start.pre.archive_version, start.import_id.clone()));
        candidates
            .into_iter()
            .map(|start| start.import_id)
            .collect()
    }

    /// Resolve the one open copied import, or a named durable receipt, under
    /// its originally accepted source namespace.
    pub fn accepted_copied_import(
        &self,
        import_id: Option<&str>,
        source_namespace: &str,
    ) -> Result<Option<(String, Option<[u8; 16]>, bool)>, OwnerSessionError> {
        let (start, complete) = match import_id {
            Some(id) => match self.import_status(id) {
                Some(ImportEpochStatus::Open(start)) => (start, false),
                Some(ImportEpochStatus::Completed { start, .. }) => (start, true),
                None => return Ok(None),
            },
            None => match self.imports.open_epoch() {
                Some(start) => (start.clone(), false),
                None => {
                    // A copied background tail is discoverable only for this exact
                    // canonical namespace and only when no current epoch owns REL.
                    let mut eligible = Vec::new();
                    let now = std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX));
                    for candidate in self.imports.statuses() {
                        let ImportEpochStatus::Open(start) = candidate else {
                            continue;
                        };
                        if !self.imports.foreground_suspended(&start.import_id)
                            || start.source_format != reliquary_archive::HERMES_COPIED_SOURCE_FORMAT
                            || start.source_namespace != source_namespace
                        {
                            continue;
                        }
                        let mut runnable = self.native_import_background_ready(&start.import_id);
                        self.scoped_insomnia_status(Some(&start.import_id), now, |s| {
                            runnable |= s.due;
                        })?;
                        if runnable {
                            eligible.push(start);
                        }
                    }
                    match eligible
                        .into_iter()
                        .min_by_key(|start| start.pre.archive_version)
                    {
                        Some(start) => (start, false),
                        None => return Ok(None),
                    }
                }
            },
        };
        if start.source_format != reliquary_archive::HERMES_COPIED_SOURCE_FORMAT
            || start.source_namespace != source_namespace
        {
            return Ok(None);
        }
        let key = super::decode_import_key(&start.import_key)
            .ok_or(OwnerSessionError::ManagementConflict)?;
        let Some(receipt) = self.native_import_receipt(&key)? else {
            return Ok(None);
        };
        Ok(Some((
            start.import_id.clone(),
            receipt.copied_source_phy,
            complete,
        )))
    }

    /// Read the active profile pinned to the import, including after settlement.
    pub fn native_import_processing_profile(
        &self,
        import_id: &str,
    ) -> Result<Option<CompatibilityProfile>, OwnerSessionError> {
        let Some(binding) = self.imports.processing_binding(import_id) else {
            return Ok(None);
        };
        let Some(profile) = binding.profile else {
            if self.imports.settlement(import_id).is_some() {
                return Err(OwnerSessionError::ManagementConflict);
            }
            return Ok(None);
        };
        self.active_compatibility_profile(CompatibilityProfileId(profile))
            .cloned()
            .map(Some)
            .ok_or_else(|| {
                OwnerSessionError::Record("import processing profile is missing or retired".into())
            })
    }
}
