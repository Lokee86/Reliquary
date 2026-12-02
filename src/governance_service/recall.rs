use super::*;
use crate::{ActivePhyRecall, RelDependencyScope, RetrievalMode};
use reliquary_governance::PolicyError;
use std::collections::BTreeSet;

pub(super) struct AuthorizedRecallScope {
    pub(super) requests: Vec<AccessRequest>,
    pub(super) grants: Vec<OwnerGrant>,
}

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
        let AuthorizedRecallScope { requests, grants } =
            self.authorized_recall_scope(session, active, &[Permission::Recall])?;
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ProductError::new(
                ProductErrorKind::Unavailable,
                "governed recall runtime is not configured",
            )
        })?;
        let instance = self.instance(session, grants, None)?;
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

    /// Mount the active REL and the allowed part of its declared parent graph.
    /// Every admitted REL has one scope satisfying the requested evidence grants.
    pub(super) fn authorized_recall_scope(
        &self,
        session: &GovernedPhySession,
        active: GovernedRelTarget,
        permissions: &[Permission],
    ) -> Result<AuthorizedRecallScope, ProductError> {
        self.check_session(session)?;
        let Some(action) = permissions.first() else {
            return Err(ProductError::invalid("recall requires an evidence grant"));
        };
        let mut requests = rel_requests(active, permissions);
        requests.push(phy_request(session, Permission::ReadPhy));
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        let mut grants = vec![OwnerGrant::ViewPhylactery(session.phy())];
        let mut pending = vec![active.owner];
        let mut visited = BTreeSet::from([active.owner]);
        while let Some(owner) = pending.pop() {
            self.ensure_mounted(owner)?;
            let grant = OwnerGrant::ViewRel(owner);
            grants.push(grant);
            let instance = self.instance(session, [grant], None)?;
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
                        action.clone(),
                    )
                    .map_err(policy_error)?;
                for scope in scopes {
                    let parent_requests = rel_requests(
                        GovernedRelTarget {
                            scope,
                            owner: parent,
                        },
                        permissions,
                    );
                    match self.catalog.authorize(&session.actor, &parent_requests) {
                        Ok(_) => {
                            requests.extend(parent_requests);
                            pending.push(parent);
                            break;
                        }
                        Err(PolicyError::Denied) => continue,
                        Err(error) => return Err(policy_error(error)),
                    }
                }
            }
        }
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        Ok(AuthorizedRecallScope { requests, grants })
    }

    pub(super) fn search_archive<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        query: &str,
        limit: usize,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        let requests = [target.request(Permission::SearchArchive)];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        self.ensure_mounted(target.owner)?;
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ProductError::new(
                ProductErrorKind::Unavailable,
                "governed retrieval runtime is not configured",
            )
        })?;
        let instance = self.instance(session, [OwnerGrant::ViewRel(target.owner)], None)?;
        let found = instance.search_archive(
            target.owner,
            query,
            crate::ArchiveSearchOptions {
                limit: Some(limit),
                embedding_route: None,
            },
            runtime,
        )?;
        let value = serde_json::json!({
            "owner_id": target.owner,
            "archive_version": found.source_archive_version,
            "generation_id": found.generation_id,
            "truncated": found.truncated,
            "hits": found.hits.into_iter().map(|hit| serde_json::json!({
                "fragment_id": hit.fragment_id,
                "conversation_id": hit.conversation_id,
                "start_node_id": hit.start_node_id,
                "end_node_id": hit.end_node_id,
                "score": hit.score,
                "passage": hit.passage,
            })).collect::<Vec<_>>(),
        });
        self.publish(session, &requests, || publish(value))
    }
}

fn rel_requests(target: GovernedRelTarget, permissions: &[Permission]) -> Vec<AccessRequest> {
    permissions
        .iter()
        .cloned()
        .map(|permission| target.request(permission))
        .collect()
}
