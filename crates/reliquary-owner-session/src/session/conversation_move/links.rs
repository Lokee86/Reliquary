//! Remap links only when their complete evidence crossed the boundary.
use super::*;
use reliquary_graph::{NodeRef, RelationChange};
use reliquary_perception_store::{
    EntityResolutionReason, MemoryEntityResolutionStatus as Status, MemoryTextField,
    identity::{IdentityOutcome, IdentityPair},
};

impl RelSession {
    fn transferred_edges(&self, t: &Transfer) -> Vec<RelationChange> {
        let ids: BTreeMap<_, _> = t
            .memories
            .iter()
            .map(|m| (m.source, m.destination))
            .collect();
        let mut edges = Vec::new();
        for (&old, &new) in &ids {
            for edge in self.common.graph.incident_relations(NodeRef::Memory(old)) {
                let NodeRef::Memory(end) = edge.target else {
                    continue;
                };
                if edge.source != NodeRef::Memory(old) {
                    continue;
                }
                if let Some(&target) = ids.get(&end) {
                    edges.push(RelationChange {
                        source: NodeRef::Memory(new),
                        target: NodeRef::Memory(target),
                        kind: edge.kind,
                        active: true,
                        origin: edge.origin,
                    });
                }
            }
        }
        edges
    }

    pub(super) fn moved_links_digest(&self, t: &Transfer) -> Result<[u8; 32], OwnerSessionError> {
        let mut h = Sha256::new();
        for edge in self.transferred_edges(t) {
            h.update(
                serde_json::to_vec(&(edge.source, edge.target, edge.kind, edge.origin))
                    .map_err(|_| conflict())?,
            );
        }
        for m in self.common.perception.mentions().filter(|m| {
            t.memories
                .binary_search_by_key(&m.key.memory_id, |r| r.source)
                .is_ok()
        }) {
            h.update(serde_json::to_vec(m).map_err(|_| conflict())?);
        }
        Ok(h.finalize().into())
    }

    fn confirmed_local_entity(
        &self,
        source: &Self,
        peer: EntityId,
    ) -> Result<Option<(EntityId, u64)>, OwnerSessionError> {
        let mut candidate = None;
        let mut cursor = None;
        loop {
            let page = self.peer_identity_pairs_after(source.owner_id, cursor, 64);
            for pair in &page {
                cursor = Some((pair.local_entity, pair.peer_entity));
                if pair.peer_entity != peer {
                    continue;
                }
                let reverse = IdentityPair {
                    local_owner: source.owner_id,
                    peer_owner: self.owner_id,
                    local_entity: peer,
                    peer_entity: pair.local_entity,
                };
                if [
                    self.identity_separation(pair, None),
                    source.identity_separation(&reverse, None),
                ]
                .into_iter()
                .flatten()
                .any(|e| {
                    matches!(
                        e.action,
                        crate::model::identity::IdentitySeparationAction::Confirm { .. }
                    )
                }) {
                    continue;
                }
                let Some(proof) = self.identity_receipt(pair, None) else {
                    continue;
                };
                if proof.outcome != IdentityOutcome::SameIdentity
                    || !self
                        .identity_evidence(pair.local_entity)?
                        .is_some_and(|e| e.references() == proof.left)
                    || !source
                        .identity_evidence(peer)?
                        .is_some_and(|e| e.references() == proof.right)
                {
                    continue;
                }
                if candidate
                    .replace((pair.local_entity, proof.left.endpoint_revision))
                    .is_some()
                {
                    return Ok(None);
                }
            }
            if page.len() < 64 {
                break;
            }
        }
        Ok(candidate)
    }
}

impl RelWriter {
    pub(super) fn copy_moved_links(
        &mut self,
        source: &RelSession,
        t: &Transfer,
    ) -> Result<(), OwnerSessionError> {
        let edges: Vec<_> = source
            .transferred_edges(t)
            .into_iter()
            .filter(|edge| {
                self.session
                    .common
                    .graph
                    .relation(edge.source, edge.target, edge.kind)
                    .is_none()
            })
            .collect();
        if !edges.is_empty() {
            let admission = GraphAdmission::for_changes(
                self.owner_id(),
                t.memories.iter().map(|m| m.destination),
                [],
            );
            self.session
                .common
                .graph
                .put(&mut self.container, &admission, &edges)?;
        }
        for mention in source.common.perception.mentions() {
            let Ok(index) = t
                .memories
                .binary_search_by_key(&mention.key.memory_id, |m| m.source)
            else {
                continue;
            };
            let row = &t.memories[index];
            let key = MemoryEntityMentionKey {
                memory_id: row.destination,
                ..mention.key
            };
            if self.session.common.perception.mention(key).is_some() {
                continue;
            }
            let item = self
                .session
                .common
                .memories
                .current(MemoryId(row.destination))?;
            let PayloadState::Available(body) = item.payload else {
                return Err(conflict());
            };
            let text = match key.field {
                MemoryTextField::Title => body.title,
                MemoryTextField::Content => body.content,
            };
            let surface = text
                .get(key.start_byte as usize..key.end_byte as usize)
                .ok_or_else(conflict)?
                .to_owned();
            let mut targets = vec![];
            let status = match &mention.status {
                Status::Unresolved { reason } => Status::Unresolved { reason: *reason },
                Status::Resolved { entity_id, .. }
                    if let Some((entity_id, version)) =
                        self.session.confirmed_local_entity(source, *entity_id)? =>
                {
                    targets.push((entity_id, version));
                    Status::Resolved {
                        entity_id,
                        reason: EntityResolutionReason::ContextMatch,
                    }
                }
                _ => Status::Unresolved {
                    reason: EntityResolutionReason::InsufficientEvidence,
                },
            };
            let request = EntityMentionCommit {
                owner_id: self.owner_id(),
                memory_revision: row.destination_revision,
                body_id: item.record.body_id,
                key,
                surface,
                expected_revision: 0,
                updated_at_ns: mention.updated_at_ns,
                status,
                target_revisions: targets,
                new_entity: None,
            };
            super::super::entity_mention::commit(
                &mut self.session.common,
                &mut self.container,
                request,
            )?;
        }
        Ok(())
    }
}
