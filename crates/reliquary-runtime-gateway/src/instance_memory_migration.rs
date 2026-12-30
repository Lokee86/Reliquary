use super::*;
use reliquary_application::memory_migration::{
    Mem0MigrationReport, MigrationDestination, prepare_mem0_migration,
};

impl Instance {
    pub fn migrate_mem0(
        &self,
        rel: OwnerId,
        phy: Option<OwnerId>,
        source: &[u8],
        mapping: &[u8],
        apply: bool,
    ) -> Result<Mem0MigrationReport, GatewayError> {
        let mut plan = prepare_mem0_migration(source, mapping, phy.is_some())
            .map_err(GatewayError::Management)?;
        // Authorize and inspect every destination before any durable publication.
        self.with_management_read(rel, false, |read| {
            plan.preview_owner(&read, self.principal(), MigrationDestination::Rel)
        })?
        .map_err(GatewayError::Management)?;
        if let Some(phy) = phy {
            self.with_management_read(phy, true, |read| {
                plan.preview_owner(&read, self.principal(), MigrationDestination::Phy)
            })?
            .map_err(GatewayError::Management)?;
        }
        self.ensure_credential_active()?;
        if apply && !plan.has_conflicts() {
            // One writer per owner; rerun source identities if a later owner
            // fails. A REL commit is never rolled back by changing its PHY.
            self.with_rel_writer(rel, |writer| plan.apply_rel(writer, self.principal()))?
                .map_err(GatewayError::Management)?;
            if let Some(phy) = phy {
                self.with_entity_phy_writer(phy, |writer| {
                    plan.apply_phy(writer, self.principal())
                })?
                .map_err(GatewayError::Management)?;
            }
        }
        Ok(plan.report())
    }
}
