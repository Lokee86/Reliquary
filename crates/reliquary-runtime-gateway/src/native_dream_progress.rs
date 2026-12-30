//! Scoped read-only projection of a native import's durable Dream ledger.
use crate::{GatewayError, Instance, OwnerId};
use reliquary_application::dream_fixed_pool::{NativeDreamCounts, native_dream_counts};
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
        if self.native_import_status(owner, import)?.is_none() {
            return Err(GatewayError::RetrievalUnavailable(
                "unknown native import epoch",
            ));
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
