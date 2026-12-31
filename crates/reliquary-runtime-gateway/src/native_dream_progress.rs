//! Scoped read-only projection of a native import's durable Dream ledger.
use crate::{GatewayError, Instance, OwnerId};
use reliquary_application::dream_fixed_pool::{
    NativeDreamCounts, NativeDreamLedger, native_dream_counts,
};
use reliquary_owner_session::MemoryId;
use std::collections::BTreeSet;

#[derive(Clone, Debug, serde::Serialize)]
pub struct NativeImportDreamProgress {
    pub import_id: String,
    /// Unknown until extraction/Insomnia has produced the accepted output set.
    pub rel: Option<NativeDreamCounts>,
    /// Unknown without an explicitly admitted destination or before extraction.
    pub phy: Option<NativeDreamCounts>,
}

impl Instance {
    pub(crate) fn import_dream_counts_for(
        &self,
        origin: OwnerId,
        owner: OwnerId,
        import: &str,
        sources: &[MemoryId],
    ) -> Result<NativeDreamCounts, GatewayError> {
        let routed = origin != owner;
        if routed {
            self.authorize_routed_owners(origin, owner)?;
        }
        let excluded = if routed {
            self.fixed_dream_withdrawn(Some(owner), sources)?
        } else {
            BTreeSet::new()
        };
        let counts = self.with_management_read(owner, routed, |read| {
            native_dream_counts(&read, sources, &excluded, origin.as_bytes(), import, routed)
        })?;
        if routed {
            self.authorize_routed_owners(origin, owner)?;
        }
        Ok(counts)
    }

    pub(crate) fn import_dream_ledger(
        &self,
        origin: OwnerId,
        owner: OwnerId,
        sources: &[MemoryId],
    ) -> Result<NativeDreamLedger, GatewayError> {
        let routed = origin != owner;
        if routed {
            self.authorize_routed_owners(origin, owner)?;
        }
        let excluded = self.fixed_dream_withdrawn(routed.then_some(owner), sources)?;
        let ledger = self.with_management_read(owner, routed, |read| {
            NativeDreamLedger::new(&read, sources, &excluded)
        })?;
        if routed {
            self.authorize_routed_owners(origin, owner)?;
        }
        Ok(ledger)
    }

    pub(crate) fn refresh_import_dream_ledger(
        &self,
        origin: OwnerId,
        owner: OwnerId,
        import: &str,
        ledger: &mut NativeDreamLedger,
        touched: &[MemoryId],
    ) -> Result<NativeDreamCounts, GatewayError> {
        let routed = origin != owner;
        if routed {
            self.authorize_routed_owners(origin, owner)?;
        }
        let excluded = if touched.is_empty() {
            BTreeSet::new()
        } else {
            self.fixed_dream_withdrawn(routed.then_some(owner), touched)?
        };
        let counts = self.with_management_read(owner, routed, |read| {
            ledger.refresh(&read, touched, &excluded);
            ledger.counts(&read, origin.as_bytes(), import, routed)
        })?;
        if routed {
            self.authorize_routed_owners(origin, owner)?;
        }
        Ok(counts)
    }

    /// Distinct from LIVE work; never acquires a second writer.
    pub fn native_import_dream_progress(
        &self,
        owner: OwnerId,
        import: &str,
        phy: Option<OwnerId>,
    ) -> Result<NativeImportDreamProgress, GatewayError> {
        if let Some(phy) = phy {
            self.authorize_routed_owners(owner, phy)?;
        }
        let mut result = NativeImportDreamProgress {
            import_id: import.into(),
            rel: None,
            phy: None,
        };
        let status =
            self.native_import_status(owner, import)?
                .ok_or(GatewayError::RetrievalUnavailable(
                    "unknown native import epoch",
                ))?;
        // Staging can be interrupted before the source receipt commits.
        // An empty queue is not evidence of completed extraction.
        if status.receipt_digest.is_none() {
            return Ok(result);
        }
        if self.insomnia_progress(owner, Some(import))?.unfinished() != 0 {
            return Ok(result);
        }
        let local = self.native_import_memory_ids(owner, import)?;
        result.rel = Some(self.import_dream_counts_for(owner, owner, import, &local)?);
        if let Some(phy) = phy {
            let routed = self.native_import_routed_memory_ids(owner, import, phy)?;
            result.phy = Some(self.import_dream_counts_for(owner, phy, import, &routed)?);
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Gateway;
    use reliquary_owner_session::{GraphAdmission, RelWriter, records::ImportEpochStatus};

    #[test]
    fn interrupted_staging_reopens_with_unknown_dream_counts() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join(format!("dream-staging-{}.rel", uuid::Uuid::new_v4()));
        let raw = [166; 16];
        let mut writer = RelWriter::create_current_path(&path, raw).unwrap();
        let ImportEpochStatus::Open(start) = writer
            .start_native_import(&"22".repeat(32), "fixture", "fixture-v1", 1)
            .unwrap()
        else {
            panic!("expected open epoch")
        };
        drop(writer);
        let gateway = Gateway::new();
        let owner = gateway
            .mount_writable_reliquary(
                &path,
                &GraphAdmission::for_replay(raw, [], [], [], [], []),
                [],
                [],
            )
            .unwrap();
        let actor = gateway.instance("operator", [owner], []).unwrap();
        let progress = actor
            .native_import_dream_progress(owner, &start.import_id, None)
            .unwrap();
        assert_eq!(progress.import_id, start.import_id);
        assert!(progress.rel.is_none() && progress.phy.is_none());
        drop(actor);
        drop(gateway);
        std::fs::remove_file(path).unwrap();
    }
}
