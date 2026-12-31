//! Public Memory-platform migration through explicit owner grants.
use crate::{Instance, OwnerGrant, OwnerId, ProductError};

pub use reliquary_application::memory_migration::{
    MAX_MEM0_EXPORT_BYTES, Mem0MigrationReport, MigrationDestination, MigrationDestinationCounts,
    MigrationRecordReport, MigrationStatus,
};

impl Instance {
    /// Preview a bounded Mem0 get_all export as foreign Memory candidates.
    /// User-bound records only enter the matching explicit PHY. The source
    /// namespace, user mapping and per-record project allowlist are supplied
    /// in mapping JSON. No inference or Archive history is generated. Apply is disabled until foreign admission is available.
    pub fn migrate_mem0(
        &self,
        rel: OwnerId,
        phy: Option<OwnerId>,
        source: &[u8],
        mapping: &[u8],
        apply: bool,
    ) -> Result<Mem0MigrationReport, ProductError> {
        if apply {
            self.require(OwnerGrant::ManageRel(rel))?;
            if let Some(owner) = phy {
                self.require(OwnerGrant::OperatePhylactery(owner))?;
            }
        } else {
            self.require_rel_read(rel)?;
            if let Some(owner) = phy {
                self.require_phy_read(owner)?;
            }
        }
        self.inner
            .migrate_mem0(rel.into(), phy.map(Into::into), source, mapping, apply)
            .map_err(Into::into)
    }
}
