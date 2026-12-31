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

pub use reliquary_application::memory_migration::apply::{
    ForeignApplyBatchResult, ForeignApplyOutcome,
};

/// Explicit filesystem staging. Never replaces or upgrades the source in
/// place. The candidate is independently verified before returning.
pub fn prepare_foreign_owner_copy(
    source: &std::path::Path,
    target: &std::path::Path,
    kind: crate::OwnerKind,
) -> Result<(), ProductError> {
    use reliquary_owner_session::records::foreign_memory::ForeignOwnerScope;
    let scope = match kind {
        crate::OwnerKind::Rel => ForeignOwnerScope::Project,
        crate::OwnerKind::Phylactery => ForeignOwnerScope::User,
    };
    reliquary_owner_session::prepare_foreign_staged_copy(source, target, scope).map_err(Into::into)
}

/// Validate the explicit staged format without opening a writer or upgrading.
pub fn is_foreign_staged_owner(
    path: &std::path::Path,
    kind: crate::OwnerKind,
) -> Result<bool, ProductError> {
    use reliquary_owner_session::records::foreign_memory::ForeignOwnerScope;
    let scope = match kind {
        crate::OwnerKind::Rel => ForeignOwnerScope::Project,
        crate::OwnerKind::Phylactery => ForeignOwnerScope::User,
    };
    reliquary_owner_session::is_foreign_staged_copy(path, scope).map_err(Into::into)
}

impl Instance {
    /// Apply only on separately staged, foreign-enabled owners, preserving
    /// source evidence as foreign and running the supported ordinary
    /// Perception/Ego pipeline with configured owner-specific routes.
    /// The caller has explicitly acknowledged linked/derived erasure is
    /// currently fail-closed; this is a draft migration feature, not native import.
    pub fn migrate_mem0_configured(
        &self,
        rel: OwnerId,
        phy: Option<OwnerId>,
        source: &[u8],
        mapping: &[u8],
        runtime: &crate::ConfiguredRuntime,
        as_of: &str,
        now_ns: i64,
        count_tokens: &(dyn Fn(&str) -> u64 + Sync),
        acknowledge_linked_erasure_hold: bool,
    ) -> Result<Vec<ForeignApplyBatchResult>, ProductError> {
        use reliquary_application::memory_migration::apply::ForeignApplyRoutes;
        use reliquary_switchboard::DecisionConsumer;
        use reliquary_vectors::SwitchboardEmbeddingEndpoint;
        if !acknowledge_linked_erasure_hold {
            return Err(ProductError::invalid(
                "foreign apply requires explicit acknowledgment of linked/derived erasure holds",
            ));
        }
        self.require(OwnerGrant::ManageRel(rel))?;
        if let Some(owner) = phy {
            self.require(OwnerGrant::OperatePhylactery(owner))?;
        }
        if !self.inner.foreign_apply_staged(rel.into(), false)? {
            return Err(ProductError::invalid(
                "REL must be an explicitly staged 2.3 copy",
            ));
        }
        if let Some(owner) = phy {
            if !self.inner.foreign_apply_staged(owner.into(), true)? {
                return Err(ProductError::invalid(
                    "PHY must be an explicitly staged 2.3 copy",
                ));
            }
        }
        let preview = self.migrate_mem0(rel, phy, source, mapping, false)?;
        if preview.conflicts > 0 || preview.unsupported > 0 || preview.unmapped > 0 {
            return Err(ProductError::invalid(
                "migration preview has unsupported, unmapped or conflicting records",
            ));
        }
        let mut results = Vec::new();
        for (owner, is_phy, needed) in
            std::iter::once((rel, false, preview.rel.planned + preview.rel.duplicates > 0)).chain(
                phy.into_iter()
                    .map(|o| (o, true, preview.phy.planned + preview.phy.duplicates > 0)),
            )
        {
            if !needed {
                continue;
            }
            let runtime = runtime.scoped(owner);
            if [
                "entity_extraction",
                "entity_resolution",
                "dream",
                "vectors",
                "perception",
                "ego",
            ]
            .iter()
            .any(|system| !runtime.permits(system))
            {
                return Err(ProductError::new(
                    crate::ProductErrorKind::Unavailable,
                    "foreign migration processing disabled by owner policy",
                ));
            }
            let unavailable = || {
                ProductError::new(
                    crate::ProductErrorKind::Unavailable,
                    "foreign migration requires configured classification, Entity, vectors, Dream, Perception and Ego routes",
                )
            };
            let classification = runtime
                .decision_endpoint_for(DecisionConsumer::EntityResolution)
                .ok_or_else(unavailable)?;
            let entity_extraction = runtime
                .entity_extraction_endpoint()
                .ok_or_else(unavailable)?;
            let entity = runtime.entity_endpoint().ok_or_else(unavailable)?;
            let dream = runtime.dream_endpoint().ok_or_else(unavailable)?;
            let perception = runtime
                .system_endpoint("perception")
                .ok_or_else(unavailable)?;
            let ego = runtime.system_endpoint("ego").ok_or_else(unavailable)?;
            let verification = runtime
                .decision_endpoint_for(DecisionConsumer::ObservationVerification)
                .ok_or_else(unavailable)?;
            let embedding = SwitchboardEmbeddingEndpoint::new(
                runtime.embedding_endpoint().ok_or_else(unavailable)?,
            );
            let routes = ForeignApplyRoutes {
                classification: classification.as_ref(),
                entity: entity.as_ref(),
                entity_extraction: entity_extraction.as_ref(),
                dream: dream.as_ref(),
                dream_verification: dream.as_ref(),
                audit: perception.as_ref(),
                ego: ego.as_ref(),
                audit_verification: verification.as_ref(),
                embedding: &embedding,
                profile: None,
                token_count: count_tokens,
                as_of,
                now_ns,
            };
            let result = self.inner.apply_mem0_owner(
                owner.into(),
                is_phy,
                phy.is_some(),
                source,
                mapping,
                &routes,
            )?;
            results.extend(result);
        }
        Ok(results)
    }
}
