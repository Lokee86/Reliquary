use super::*;
use crate::instance_observation_reads::ObservationRead;
use crate::instance_owner::RelMount;
use crate::{
    diagnostics::{self, OperationReference, with_operation_reference},
    live_status::work_failure,
};
use reliquary_application::native_import_source::{
    HermesCopiedSource, HermesCopiedSourceTurn, HermesCopyScope, HermesCopySourceChange,
    HermesCopySourceChangeReceipt, NativeImportPlan, NativeImportStageError,
    NativeImportStageResult, NativeImportStatus, apply_hermes_copy_source_change,
    native_import_status, read_hermes_archive_excerpt, read_hermes_archive_range,
    read_hermes_copy_active_message_uids, read_hermes_copy_source, tombstone_hermes_copy,
};
use reliquary_owner_session::{MemoryRetentionBinding, MemoryRetentionStatus};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConversationMoveReceipt {
    pub move_id: String,
    pub source: [u8; 16],
    pub destination: [u8; 16],
    pub previous_head: [u8; 32],
    pub resulting_head: [u8; 32],
    pub receipt_digest: [u8; 32],
    pub transfer_digest: [u8; 32],
    pub generation: u64,
    pub source_work: bool,
    pub destination_work: bool,
    pub work_phy: Option<[u8; 16]>,
    pub histories: [[u8; 32]; 2],
}

impl Instance {
    pub fn move_hermes_copy(
        &self,
        request: reliquary_owner_session::model::MoveRequest,
        keys: [Option<&reliquary_owner_session::ProtectionKey>; 2],
    ) -> Result<ConversationMoveReceipt, GatewayError> {
        let from = OwnerId::from_bytes(request.source);
        let to = OwnerId::from_bytes(request.destination);
        if from == to {
            return Err(GatewayError::NativeImportConflict);
        }
        self.with_processing_publication(|| {
            let _credentials = self
                .credential_publication
                .read()
                .map_err(|_| GatewayError::RegistryPoisoned)?;
            self.authorize_rel_access(from)?;
            self.authorize_rel_access(to)?;
            let _topology = self
                .rel_topology
                .read()
                .map_err(|_| GatewayError::RegistryPoisoned)?;
            let get = |id| -> Result<_, GatewayError> {
                let owners = self
                    .owners
                    .read()
                    .map_err(|_| GatewayError::RegistryPoisoned)?;
                match owners.get(&id) {
                    Some(MountedOwner::RelWriter(w)) => Ok(Arc::clone(w)),
                    _ => Err(GatewayError::WriterUnavailable),
                }
            };
            let a = get(from.min(to))?;
            let b = get(from.max(to))?;
            let mut left = a
                .writer
                .lock()
                .map_err(|_| GatewayError::RegistryPoisoned)?;
            let mut right = b
                .writer
                .lock()
                .map_err(|_| GatewayError::RegistryPoisoned)?;
            let (source, destination) = if from < to {
                (&mut *left, &mut *right)
            } else {
                (&mut *right, &mut *left)
            };
            let plan = source.prepare_conversation_move(destination, request)?;
            if let Some(phy) = plan.receipt.copied_source_phy {
                self.authorize_ego_phy(OwnerId::from_bytes(phy))?;
            }
            self.ensure_credential_active()?;
            source.upgrade_move_pair(destination, &plan.request.id, keys)?;
            source.move_conversation(destination, &plan)?;
            self.ensure_credential_active()?;
            Ok(ConversationMoveReceipt {
                move_id: plan.request.id,
                source: plan.request.source,
                destination: plan.request.destination,
                previous_head: plan.request.head,
                resulting_head: plan.receipt.import_key,
                receipt_digest: plan.receipt.receipt_digest,
                transfer_digest: plan.digest,
                generation: plan.lineage.len() as u64 + 1,
                source_work: !plan.work.split.is_empty(),
                destination_work: !plan.work.pending.is_empty()
                    || !plan.work.reextract.is_empty()
                    || plan.work.settled.len() < plan.memories.len(),
                work_phy: plan.receipt.copied_source_phy,
                histories: plan.histories,
            })
        })?
    }

    pub fn moved_work_destination(
        &self,
        owner: OwnerId,
        namespace: &str,
        chat: &str,
        id: &str,
    ) -> Result<Option<Option<OwnerId>>, GatewayError> {
        self.with_reliquary(owner, |rel| {
            rel.moved_work_destination(namespace, chat, id)
                .map(|p| p.map(OwnerId::from_bytes))
        })
    }

    pub fn prepare_memory_retention(
        &self,
        owner: OwnerId,
        turn_key: [u8; 32],
        phy: Option<OwnerId>,
    ) -> Result<MemoryRetentionBinding, GatewayError> {
        if let Some(phy) = phy {
            self.authorize_routed_owners(owner, phy)?;
            self.with_entity_phy_writer(phy, |_| ())?;
        }
        self.with_writable_reliquary(owner, |session| {
            let mut binding = session.memory_retention_binding([0; 32], phy.map(OwnerId::as_bytes));
            let mut digest = Sha256::new();
            digest.update(b"reliquary/live-memory-retention/v1\0");
            digest.update(binding.owner);
            digest.update(binding.history_generation);
            digest.update((self.principal().len() as u64).to_le_bytes());
            digest.update(self.principal().as_bytes());
            digest.update(turn_key);
            binding.request_id = digest.finalize().into();
            binding
        })
    }

    pub fn admit_native_memory_retention(
        &self,
        owner: OwnerId,
        binding: MemoryRetentionBinding,
        conversation: &str,
        branch: &str,
        node: &str,
    ) -> Result<(), GatewayError> {
        if let Some(phy) = binding.phy.map(OwnerId::from_bytes) {
            self.authorize_routed_owners(owner, phy)?;
            self.with_entity_phy_writer(phy, |_| ())?;
        }
        Ok(self.with_rel_writer(owner, |writer| {
            writer.admit_native_memory_retention(
                binding,
                conversation,
                branch,
                node,
                self.principal(),
            )
        })??)
    }

    pub fn memory_retention_status(
        &self,
        owner: OwnerId,
        request: [u8; 32],
        conversation: Option<&str>,
    ) -> Result<Option<MemoryRetentionStatus>, GatewayError> {
        let mount = RelMount::capture(self, owner)?;
        let (mut status, removal_version) = self.with_reliquary(owner, |session| {
            (
                session.memory_retention_status(request, self.principal(), conversation),
                session.archive_source_removal_version(),
            )
        })?;
        if let Some(MemoryRetentionStatus::Saved { memory }) = &status
            && memory.owner != owner.as_bytes()
        {
            let eligible =
                self.with_observation_read(OwnerId::from_bytes(memory.owner), true, |read| {
                    match read {
                        ObservationRead::Phy(phy) => phy.retained_memory_available(memory),
                        ObservationRead::PhyWriter(phy) => phy.retained_memory_available(memory),
                        ObservationRead::Rel(_) => false,
                    }
                });
            if !matches!(eligible, Ok(true)) {
                status = Some(MemoryRetentionStatus::Unavailable {
                    reason: "memory_unavailable",
                });
            }
        }
        self.recheck_archive_removal_version(owner, &mount, removal_version)?;
        Ok(status)
    }

    pub fn copied_import_destination(
        &self,
        owner: OwnerId,
        import: &str,
    ) -> Result<Option<OwnerId>, GatewayError> {
        let destination = self
            .with_reliquary(owner, |reader| reader.copied_import_destination(import))??
            .flatten()
            .map(OwnerId::from_bytes);
        if let Some(phy) = destination {
            self.authorize_ego_phy(phy)?;
        }
        Ok(destination)
    }

    /// Inspect an already accepted copied receipt for the trusted service's exact namespace.
    pub fn accepted_copied_import(
        &self,
        owner: OwnerId,
        import_id: Option<&str>,
        namespace: &str,
    ) -> Result<Option<(String, Option<OwnerId>, bool)>, GatewayError> {
        let receipt = self.with_reliquary(owner, |rel| {
            rel.accepted_copied_import(import_id, namespace)
        })??;
        if let Some((_, Some(phy), _)) = &receipt {
            self.authorize_ego_phy(OwnerId::from_bytes(*phy))?;
        }
        Ok(receipt.map(|(id, phy, complete)| (id, phy.map(OwnerId::from_bytes), complete)))
    }

    /// Discover exact canonical candidates without admitting a new writer or
    /// overlooking managed-only background work after native settlement.
    pub fn accepted_copied_import_ids(
        &self,
        owner: OwnerId,
        namespace: &str,
    ) -> Result<Vec<String>, GatewayError> {
        let candidates =
            self.with_reliquary(owner, |rel| rel.accepted_copied_import_ids(namespace))?;
        let mut result = Vec::new();
        for id in candidates {
            if matches!(
                self.accepted_copied_import(owner, Some(&id), namespace),
                Ok(Some(_))
            ) {
                result.push(id);
            }
        }
        Ok(result)
    }

    pub fn stage_native_import(
        &self,
        owner: OwnerId,
        plan: NativeImportPlan,
    ) -> Result<NativeImportStageResult, GatewayError> {
        let destination = plan.copied_source_phy().map(OwnerId::from_bytes);
        if let Some(phy) = destination {
            self.authorize_routed_owners(owner, phy)?;
            self.with_entity_phy_writer(phy, |_| ())?;
        }
        let status = self.watch_work(owner, true, LiveWorkflow::Import, || true);
        let reference = OperationReference::current_or_new();
        status.queued(reference);
        with_operation_reference(reference, || {
            let result = self
                .with_rel_writer(owner, |writer| {
                    status.begin(LiveStage::Import, reference, None);
                    plan.stage(writer, self.principal(), || match destination {
                        Some(phy) => self.authorize_routed_owners(owner, phy).is_ok(),
                        None => self.ensure_credential_active().is_ok(),
                    })
                })
                .and_then(|result| result.map_err(import_error));
            match &result {
                Ok(receipt) => {
                    if !receipt.already_staged {
                        status.committed(
                            LiveStage::Import,
                            Some(LiveCounts {
                                completed: receipt.episode_ids.len(),
                                pending: None,
                                partial: false,
                            }),
                        );
                    }
                    status.complete();
                }
                Err(error) => {
                    let detail = work_failure(error);
                    status.failed(detail);
                    diagnostics::report_failure("native_import", "staging", &detail);
                }
            }
            result
        })
    }

    pub fn read_hermes_archive_range(
        &self,
        owner: OwnerId,
        conversation_id: &str,
        start_node_id: &str,
        end_node_id: &str,
        source_archive_version: u64,
    ) -> Result<Option<Vec<HermesCopiedSourceTurn>>, GatewayError> {
        self.authorize_rel_access(owner)?;
        let mount = RelMount::capture(self, owner)?;
        let (result, removal_version) = self.with_reliquary(owner, |session| {
            (
                read_hermes_archive_range(
                    session,
                    conversation_id,
                    start_node_id,
                    end_node_id,
                    source_archive_version,
                    self.principal(),
                ),
                session.archive_source_removal_version(),
            )
        })?;
        self.recheck_archive_removal_version(owner, &mount, removal_version)?;
        Ok(result?)
    }

    pub fn read_hermes_archive_excerpt(
        &self,
        owner: OwnerId,
        fragment: [u8; 32],
        source_archive_version: u64,
    ) -> Result<Option<(HermesCopiedSource, String)>, GatewayError> {
        self.authorize_rel_access(owner)?;
        let mount = RelMount::capture(self, owner)?;
        let (result, removal_version) = self.with_reliquary(owner, |session| {
            (
                read_hermes_archive_excerpt(
                    session,
                    fragment,
                    source_archive_version,
                    self.principal(),
                ),
                session.archive_source_removal_version(),
            )
        })?;
        self.recheck_archive_removal_version(owner, &mount, removal_version)?;
        Ok(result?)
    }

    pub fn read_hermes_copy_source(
        &self,
        owner: OwnerId,
        scope: &HermesCopyScope,
        source_sha256: [u8; 32],
        start_message_uid: &str,
        end_message_uid: &str,
    ) -> Result<Option<Vec<HermesCopiedSourceTurn>>, GatewayError> {
        self.authorize_rel_access(owner)?;
        let mount = RelMount::capture(self, owner)?;
        let (result, removal_version) = self.with_reliquary(owner, |session| {
            (
                read_hermes_copy_source(
                    session,
                    scope,
                    source_sha256,
                    start_message_uid,
                    end_message_uid,
                    self.principal(),
                ),
                session.archive_source_removal_version(),
            )
        })?;
        self.recheck_archive_removal_version(owner, &mount, removal_version)?;
        Ok(result?)
    }

    pub fn read_hermes_copy_active_message_uids(
        &self,
        owner: OwnerId,
        scope: &HermesCopyScope,
        source_sha256: [u8; 32],
        from_leaf: usize,
        limit: usize,
    ) -> Result<Option<Vec<String>>, GatewayError> {
        self.authorize_rel_access(owner)?;
        let mount = RelMount::capture(self, owner)?;
        let (result, removal_version) = self.with_reliquary(owner, |session| {
            (
                read_hermes_copy_active_message_uids(
                    session,
                    scope,
                    source_sha256,
                    from_leaf,
                    limit,
                    self.principal(),
                ),
                session.archive_source_removal_version(),
            )
        })?;
        self.recheck_archive_removal_version(owner, &mount, removal_version)?;
        Ok(result?)
    }

    pub fn apply_hermes_copy_source_change(
        &self,
        owner: OwnerId,
        scope: &HermesCopyScope,
        source_sha256: [u8; 32],
        event_id: &str,
        change: HermesCopySourceChange,
    ) -> Result<HermesCopySourceChangeReceipt, GatewayError> {
        self.with_rel_writer(owner, |writer| {
            apply_hermes_copy_source_change(
                writer,
                scope,
                source_sha256,
                event_id,
                change,
                self.principal(),
                || self.ensure_credential_active().is_ok(),
            )
        })?
        .map_err(import_error)
    }

    pub fn tombstone_hermes_copy(
        &self,
        owner: OwnerId,
        scope: &HermesCopyScope,
        source_sha256: [u8; 32],
    ) -> Result<bool, GatewayError> {
        self.with_rel_writer(owner, |writer| {
            tombstone_hermes_copy(writer, scope, source_sha256, self.principal(), || {
                self.ensure_credential_active().is_ok()
            })
        })?
        .map_err(import_error)
    }

    pub fn close_native_import_archive_stage(
        &self,
        owner: OwnerId,
        import_id: &str,
    ) -> Result<bool, GatewayError> {
        Ok(self.with_rel_writer(owner, |writer| {
            writer.close_native_import_archive_stage(import_id)
        })??)
    }

    pub fn native_import_foreground_receipt(
        &self,
        owner: OwnerId,
        import_id: &str,
    ) -> Result<Option<reliquary_owner_session::ImportForegroundNativeReceipt>, GatewayError> {
        self.authorize_native_foreground_destination(owner, import_id)?;
        self.with_writable_reliquary(owner, |session| {
            session.native_import_foreground_receipt(import_id).cloned()
        })
    }
    pub fn finish_native_import_foreground(
        &self,
        owner: OwnerId,
        import_id: &str,
    ) -> Result<(), GatewayError> {
        self.authorize_native_foreground_destination(owner, import_id)?;
        Ok(self.with_rel_writer(owner, |writer| {
            writer.finish_native_import_foreground(import_id)
        })??)
    }

    pub fn native_import_background_receipt(
        &self,
        owner: OwnerId,
        import_id: &str,
    ) -> Result<Option<reliquary_owner_session::ImportForegroundNativeReceipt>, GatewayError> {
        self.authorize_native_foreground_destination(owner, import_id)?;
        self.with_writable_reliquary(owner, |session| {
            session.native_import_background_receipt(import_id).cloned()
        })
    }
    pub fn finish_native_import_background(
        &self,
        owner: OwnerId,
        import_id: &str,
    ) -> Result<(), GatewayError> {
        self.authorize_native_foreground_destination(owner, import_id)?;
        Ok(self.with_rel_writer(owner, |writer| {
            writer.yield_native_import_background(import_id, true)
        })??)
    }

    fn authorize_native_foreground_destination(
        &self,
        owner: OwnerId,
        id: &str,
    ) -> Result<(), GatewayError> {
        let destination = self
            .with_writable_reliquary(owner, |session| {
                session.native_import_processing_destination(id)
            })?
            .map(OwnerId::from_bytes);
        self.require_source_processing_destination(owner, destination)
    }
    pub fn resume_native_import_managed_background(
        &self,
        owner: OwnerId,
        id: &str,
    ) -> Result<(), GatewayError> {
        self.authorize_native_foreground_destination(owner, id)?;
        if self.with_writable_reliquary(owner, |session| {
            session
                .open_native_import_id()
                .is_some_and(|open| open != id)
        })? {
            return Err(GatewayError::ProcessingLeaseBusy);
        }
        Ok(self.with_rel_writer(owner, |writer| {
            writer.resume_native_import_managed_background(id)
        })??)
    }
    pub fn suspend_native_import_managed_background(
        &self,
        owner: OwnerId,
        id: &str,
    ) -> Result<(), GatewayError> {
        self.authorize_native_foreground_destination(owner, id)?;
        Ok(self.with_rel_writer(owner, |writer| {
            writer.yield_native_import_background(id, false)
        })??)
    }
    pub fn native_import_managed_ready(
        &self,
        owner: OwnerId,
        id: &str,
    ) -> Result<bool, GatewayError> {
        self.authorize_native_foreground_destination(owner, id)?;
        self.with_writable_reliquary(owner, |session| session.native_import_managed_ready(id))
    }
    pub fn native_import_background_ready(
        &self,
        owner: OwnerId,
        id: &str,
    ) -> Result<bool, GatewayError> {
        self.authorize_native_foreground_destination(owner, id)?;
        self.with_writable_reliquary(owner, |session| {
            session.native_import_background_ready(id)
                && session.open_native_import_id() == Some(id)
        })
    }
    pub fn native_import_statuses(
        &self,
        owner: OwnerId,
    ) -> Result<Vec<NativeImportStatus>, GatewayError> {
        self.with_reliquary(owner, |session| {
            session
                .native_import_ids()
                .iter()
                .filter_map(|id| native_import_status(session, id))
                .collect()
        })
    }

    pub fn native_import_status(
        &self,
        owner: OwnerId,
        import_id: &str,
    ) -> Result<Option<NativeImportStatus>, GatewayError> {
        self.with_reliquary(owner, |session| native_import_status(session, import_id))
    }
}

fn import_error(error: NativeImportStageError) -> GatewayError {
    match error {
        NativeImportStageError::Conflict => GatewayError::NativeImportConflict,
        NativeImportStageError::Revoked => GatewayError::CredentialRevoked,
        NativeImportStageError::Owner(error) => GatewayError::OwnerSession(error),
    }
}
