use super::*;
use crate::{ActivePhyRecall, RelDependencyScope, RetrievalMode};
use std::collections::BTreeSet;

impl GovernedService {
    pub(super) fn recall<T>(
        &self,
        session: &GovernedPhySession,
        active: GovernedRelTarget,
        query: &str,
        turn: &str,
        limit: usize,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        let mut requests = vec![
            active.request(Permission::Recall),
            phy_request(session, Permission::ReadPhy),
        ];
        let mut grants = vec![OwnerGrant::ViewPhylactery(session.phy())];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ProductError::new(
                ProductErrorKind::Unavailable,
                "governed recall runtime is not configured",
            )
        })?;

        let mut pending = vec![active.owner];
        let mut visited = BTreeSet::from([active.owner]);
        while let Some(owner) = pending.pop() {
            self.ensure_mounted(owner)?;
            let grant = OwnerGrant::ViewRel(owner);
            grants.push(grant);
            let instance = self.instance(session, [grant], false)?;
            let dependencies = instance.workspace_management(owner)?.rel_dependencies()?;
            for parent in dependencies.dependencies {
                if !visited.insert(parent) {
                    continue;
                }
                let scopes = self
                    .catalog
                    .authorized_rel_scopes(
                        &session.actor,
                        RelOwnerId::from_bytes(parent.as_bytes()),
                        Permission::Recall,
                    )
                    .map_err(policy_error)?;
                if let Some(scope) = scopes.into_iter().next() {
                    requests.push(
                        GovernedRelTarget {
                            scope,
                            owner: parent,
                        }
                        .request(Permission::Recall),
                    );
                    pending.push(parent);
                }
            }
        }
        let instance = self.instance(session, grants, false)?;
        let retrieval = instance.begin_scoped_retrieval_with_dependencies(
            active.owner,
            ActivePhyRecall::new(session.phy()),
            turn,
            RetrievalMode::Inspect,
            RelDependencyScope::All,
        )?;
        let value = encode(instance.memory_query_limited(&retrieval, query, runtime, limit)?)?;
        self.publish(session, &requests, || publish(value))
    }
}
