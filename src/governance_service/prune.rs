//! Create-only encrypted terminal pruning of a registered REL history.

use super::*;
use crate::MemoryId;

impl GovernedService {
    pub(super) fn prune_registered<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        selected: &[MemoryId],
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        let requests = [target.request(Permission::PruneMemory)];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        if selected.is_empty() || selected.len() > 128 {
            return Err(ProductError::invalid(
                "pruning requires between 1 and 128 explicit terminal Memories",
            ));
        }
        self.ensure_mounted(target.owner)?;
        let _writes = self.writes.lock().map_err(|_| unavailable())?;
        let registration = self
            .keys
            .owner_file(target.owner.as_bytes())
            .map_err(custody_error)?
            .filter(|record| record.installed)
            .ok_or_else(locked)?;
        let key = self
            .keys
            .owner_key(registration.header)
            .map_err(custody_error)?;
        let instance = self.instance(session, [OwnerGrant::OperateRel(target.owner)], None)?;
        let directory = self.directory.join("artifacts");
        fs::create_dir_all(&directory).map_err(io_error)?;
        let stage = tempfile::Builder::new()
            .prefix(".prune-")
            .tempdir_in(&directory)
            .map_err(io_error)?;
        let candidate = stage.path().join("owner.rel");
        let report = instance
            .inner
            .stage_protected_terminal_memory_prune(
                target.owner.into(),
                &candidate,
                selected,
                registration.header,
                &key,
            )
            .map_err(|_| {
                ProductError::new(
                    ProductErrorKind::Verification,
                    "protected terminal Memory prune could not be verified",
                )
            })?;
        let artifact_id = Uuid::new_v4();
        let destination = directory.join(format!("{artifact_id}.rel"));
        let receipt = serde_json::json!({
            "artifact_id": artifact_id,
            "owner_id": target.owner,
            "pruned_memories": report.pruned_memories,
            "source_bytes": report.source_bytes,
            "transformed_bytes": report.transformed_bytes,
            "manifest_digest": report.manifest_digest,
        });
        self.publish(session, &requests, || {
            fs::hard_link(candidate, destination).map_err(io_error)?;
            #[cfg(unix)]
            fs::File::open(&directory)
                .and_then(|directory| directory.sync_all())
                .map_err(io_error)?;
            Ok(publish(receipt))
        })?
    }
}
