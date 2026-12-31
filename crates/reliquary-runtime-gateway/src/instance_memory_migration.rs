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
        if apply {
            return Err(GatewayError::Management(
                reliquary_application::ManagementError::InvalidInput(
                    "foreign Memory publication is not implemented; run preview",
                ),
            ));
        }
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
        Ok(plan.report())
    }
}

impl Instance {
    pub fn foreign_apply_staged(&self, owner: OwnerId, is_phy: bool) -> Result<bool, GatewayError> {
        self.with_management_read(owner, is_phy, |read| read.foreign_admission_enabled())
    }
    /// Governed owner-local staged migration. Product facade verifies explicit
    /// grants, configuration policy and the overall mapping before invoking.
    pub fn apply_mem0_owner<E: reliquary_application::EmbeddingEndpoint>(
        &self,
        owner: OwnerId,
        is_phy: bool,
        has_phy: bool,
        source: &[u8],
        mapping: &[u8],
        routes: &reliquary_application::memory_migration::apply::ForeignApplyRoutes<'_, E>,
    ) -> Result<
        Vec<reliquary_application::memory_migration::apply::ForeignApplyBatchResult>,
        GatewayError,
    > {
        use reliquary_application::memory_migration::apply::{
            MigrationWriter, apply_foreign_owner,
        };
        let mut plan =
            prepare_mem0_migration(source, mapping, has_phy).map_err(GatewayError::Management)?;
        self.with_management_read(owner, is_phy, |read| read.foreign_admission_enabled())?
            .then_some(())
            .ok_or_else(|| {
                GatewayError::Management(reliquary_application::ManagementError::InvalidInput(
                    "foreign apply requires an explicitly upgraded staged 2.3 owner",
                ))
            })?;
        let principal = self.principal();
        let outcome = if is_phy {
            self.with_entity_phy_writer(owner, |writer| {
                apply_foreign_owner(
                    &mut plan,
                    &mut MigrationWriter::Phy(writer),
                    principal,
                    routes,
                )
            })?
        } else {
            self.with_rel_writer(owner, |writer| {
                apply_foreign_owner(
                    &mut plan,
                    &mut MigrationWriter::Rel(writer),
                    principal,
                    routes,
                )
            })?
        };
        outcome.map_err(|error| {
            GatewayError::Management(reliquary_application::ManagementError::Owner(error))
        })
    }
}
