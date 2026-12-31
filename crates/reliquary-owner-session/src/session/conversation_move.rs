//! Writer-only transfer of one verified copy. The two leases are held in owner order.
use super::*;
mod links;
mod vectors;
mod work;
use reliquary_archive::{AttachmentInput, EpisodeId, MovePhase, MoveRequest, Transfer, TurnInput};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

fn conflict() -> OwnerSessionError {
    OwnerSessionError::ManagementStale
}
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl RelWriter {
    pub fn needs_move_upgrade(&self) -> bool {
        self.container.version() != reliquary_container::REL_2_2
    }
    pub fn move_path(&self) -> &Path {
        self.container.path()
    }
    pub fn upgrade_for_move(
        &self,
        path: &Path,
        key: Option<&ProtectionKey>,
    ) -> Result<Self, OwnerSessionError> {
        self.session.ensure_write_certain()?;
        if self.session.imports.has_parked() || self.session.imports.has_background_imports() {
            return Err(conflict());
        }
        let container = self.container.upgrade_rel_copy(path, key)?;
        let session = RelSession::open_leased_current(&container)?;
        if session.history_generation != self.session.history_generation
            || session.archive_version() != self.session.archive_version()
            || session.memory_version() != self.session.memory_version()
        {
            return Err(conflict());
        }
        Ok(Self {
            container,
            session,
            checkpoint: None,
            verified_dream_import: None,
        })
    }

    pub fn prepare_conversation_move(
        &self,
        to: &Self,
        request: MoveRequest,
    ) -> Result<Transfer, OwnerSessionError> {
        self.check_move_source(&request)?;
        to.ensure_write_ready()?;
        let histories = [
            self.session.history_generation,
            to.session.history_generation,
        ];
        if self.owner_id() != request.source || to.owner_id() != request.destination {
            return Err(conflict());
        }
        if let Some(entry) = self.session.archive.move_by_id(&request.id) {
            if entry.phase != MovePhase::Depart
                || entry.transfer.request != request
                || entry.transfer.histories != histories
                || !to
                    .session
                    .archive
                    .move_by_id(&request.id)
                    .is_some_and(|m| m.transfer == entry.transfer)
            {
                return Err(conflict());
            }
            return Ok(entry.transfer.clone());
        }
        let c = &request.conversation;
        if self
            .session
            .archive
            .copied_source_head(&request.namespace, &request.source_id, c, &request.head)?
            .is_none()
        {
            return Err(conflict());
        }
        let mut t = self.session.archive.plan_move(request, histories)?;
        let nodes: BTreeSet<_> = t.messages().iter().map(|m| m.source_id.clone()).collect();
        let conversation = t.request.conversation.clone();
        let c = &conversation;
        let mut hash = Sha256::new();
        for message in t.messages() {
            let uid = &message.source_id;
            let node = self.session.archive.node(c, uid).ok_or_else(conflict)?;
            let (input, echo) = self.session.transfer_turn(c, uid)?;
            hash.update(
                serde_json::to_vec(&(node, echo))
                    .map_err(|e| OwnerSessionError::Record(e.to_string()))?,
            );
            if let Some(existing) = to.session.archive.node(c, uid) {
                if existing != node
                    || to
                        .session
                        .archive
                        .resolved_turn(c, uid)?
                        .ok_or_else(conflict)?
                        .content
                        != input.content
                {
                    return Err(conflict());
                }
            }
        }
        let episodes = self.session.transfer_episodes(c, &nodes);
        self.session.plan_extraction(&mut t, &episodes)?;
        for episode in episodes.values() {
            hash.update(
                serde_json::to_vec(episode)
                    .map_err(|e| OwnerSessionError::Record(e.to_string()))?,
            );
        }
        let memories = &self.session.common.memories;
        for id in memories.memory_ids() {
            let Some(record) = memories.record_at_cut(id, u64::MAX) else {
                continue;
            };
            if !self.session.source_eligibility().allows(record) {
                continue;
            }
            let typed = record.source_ref.as_ref();
            if typed.is_some_and(|s| s.owner_id != hex(&self.owner_id())) {
                continue;
            }
            let mut selected = false;
            let mut outside = false;
            for (conversation, node) in [
                (
                    record.content_source_conversation_id.as_ref(),
                    record.content_source_node_id.as_ref(),
                ),
                (
                    record.grounding_source_conversation_id.as_ref(),
                    record.grounding_source_node_id.as_ref(),
                ),
                (
                    typed.and_then(|s| s.content_source_conversation_id.as_ref()),
                    typed.and_then(|s| s.content_source_node_id.as_ref()),
                ),
                (
                    typed.and_then(|s| s.grounding_source_conversation_id.as_ref()),
                    typed.and_then(|s| s.grounding_source_node_id.as_ref()),
                ),
            ] {
                if let Some(conversation) = conversation {
                    if conversation == c && node.is_some_and(|n| nodes.contains(n)) {
                        selected |= node.is_some_and(|n| !t.shared.contains(n));
                    } else {
                        outside = true;
                    }
                }
            }
            for episode in [record.source_episode_id, typed.map(|s| s.source_episode_id)]
                .into_iter()
                .flatten()
            {
                if let Some(ep) = episodes.get(&EpisodeId(episode)) {
                    selected |= !t.shared.contains(&ep.end_node_id);
                } else {
                    outside = true;
                }
            }
            if selected && outside {
                t.work.split.push((id.0, record.revision));
                for (chat, node) in self.session.extraction_anchors(record)? {
                    if &chat == c && nodes.contains(&node) && !t.shared.contains(&node) {
                        t.work.reextract.insert(node);
                    }
                }
            }
            if !selected || outside {
                continue;
            }
            let current = memories.current(id)?;
            if !matches!(current.payload, PayloadState::Available(_)) {
                return Err(conflict());
            }
            let origin = self
                .session
                .archive
                .last_move(c)
                .and_then(|m| m.transfer.memories.iter().find(|r| r.destination == id.0))
                .map_or((self.owner_id(), id.0), |r| r.origin);
            let previous = to
                .session
                .archive
                .moves()
                .iter()
                .rev()
                .filter(|m| {
                    m.phase == MovePhase::Depart
                        && m.transfer.request.conversation == *c
                        && t.lineage.contains(&m.transfer.request.id)
                })
                .find_map(|m| m.transfer.memories.iter().find(|r| r.origin == origin));
            let mutation = mutation(&t.request, id);
            let mut mapped = previous.map_or_else(
                || reliquary_memory_core::memory_id(&mutation),
                |r| MemoryId(r.source),
            );
            let target = &to.session.common.memories;
            if let Some(old) = target.record_at_cut(mapped, u64::MAX) {
                if old.body_id != record.body_id {
                    mapped = reliquary_memory_core::memory_id(&mutation);
                }
            }
            let destination_revision = match target.record_at_cut(mapped, u64::MAX) {
                Some(r) if r.mutation_id == mutation && r.body_id == record.body_id => r.revision,
                Some(r)
                    if previous
                        .is_some_and(|p| p.source == mapped.0 && p.revision == r.revision) =>
                {
                    r.revision.checked_add(1).ok_or_else(conflict)?
                }
                Some(_) => return Err(conflict()),
                None if target.revision_records_at_cut(mapped, u64::MAX).is_some() => {
                    return Err(conflict());
                }
                None => 1,
            };
            hash.update(
                serde_json::to_vec(&(
                    record,
                    self.session.freshness_record(FreshnessMemoryId(id.0))?,
                ))
                .map_err(|e| OwnerSessionError::Record(e.to_string()))?,
            );
            if self.session.common.dreams.settlement_position(id).is_some() {
                t.work.settled.insert(mapped.0);
            }
            t.memories.push(reliquary_archive::MovedMemory {
                origin,
                source: id.0,
                revision: record.revision,
                destination: mapped.0,
                destination_revision,
            });
        }
        self.session.plan_retentions(&mut t, &episodes)?;
        self.session.bind_moved_fragments(&mut t, &nodes)?;
        t.memories.sort_by_key(|r| r.source);
        t.work.split.sort();
        hash.update(self.session.moved_links_digest(&t)?);
        t.seal(hash.finalize().into())?;
        self.session.archive.check_move(&t, MovePhase::Depart)?;
        if let Some(prior) = to.session.archive.move_by_id(&t.request.id) {
            if prior.transfer != t || prior.phase != MovePhase::Prepare {
                return Err(conflict());
            }
        } else {
            to.session.archive.check_move(&t, MovePhase::Prepare)?;
        }
        Ok(t)
    }

    pub fn move_conversation(
        &mut self,
        to: &mut Self,
        t: &Transfer,
    ) -> Result<(), OwnerSessionError> {
        if self.needs_move_upgrade()
            || to.needs_move_upgrade()
            || [
                self.session.history_generation,
                to.session.history_generation,
            ] != t.histories
            || self.owner_id() != t.request.source
            || to.owner_id() != t.request.destination
        {
            return Err(conflict());
        }
        if let Some(start) = self.session.imports.open_epoch().cloned()
            && self.session.imports.settlement(&start.import_id).is_some()
        {
            self.complete_native_import(&start.import_id, start.started_at_ns)?;
        }
        let id = &t.request.id;
        if let Some(last) = self.session.archive.move_by_id(id) {
            if last.phase != MovePhase::Depart || last.transfer != *t {
                return Err(conflict());
            }
            let incoming = to.session.archive.move_by_id(id).ok_or_else(conflict)?;
            if incoming.transfer != *t {
                return Err(conflict());
            }
            if incoming.phase == MovePhase::Activate {
                if to.session.archive.last_move(&t.request.conversation) == Some(incoming)
                    && self.session.archive.last_move(&t.request.conversation) == Some(last)
                    && to
                        .session
                        .archive
                        .conversation_tombstone(&t.request.conversation)
                        .is_none()
                {
                    return self.finish_handoff(to, t);
                }
                return Ok(());
            }
        } else {
            if to.session.archive.move_by_id(id).is_none() {
                to.publish_move_phase(t, MovePhase::Prepare)?;
            }
            if let Err(error) = to.copy_evidence(&self.session, t) {
                if to.container.writer_lease_proof() != to.session.writer_lease_proof {
                    to.session.write_poisoned = true;
                    to.checkpoint = None;
                }
                return Err(error);
            }
            to.session.archive.check_move(t, MovePhase::Activate)?;
            self.publish_move_phase(t, MovePhase::Depart)?;
        }
        self.release_import(t)?;
        to.publish_move_phase(t, MovePhase::Activate)?;
        self.finish_handoff(to, t)
    }

    fn publish_move_phase(
        &mut self,
        t: &Transfer,
        phase: MovePhase,
    ) -> Result<(), OwnerSessionError> {
        if phase == MovePhase::Depart {
            self.check_move_source(&t.request)?;
        } else {
            self.ensure_write_ready()?;
        }
        if let Err(err) = self
            .session
            .archive
            .publish_move(&mut self.container, t, phase)
        {
            if matches!(err, reliquary_archive::ArchiveError::Container(_)) {
                self.session.write_poisoned = true;
            }
            return Err(err.into());
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        if phase == MovePhase::Activate {
            self.session
                .common
                .dreams
                .accept_moved_settlements(t)
                .map_err(OwnerSessionError::Record)?;
        }
        Ok(())
    }

    fn copy_evidence(
        &mut self,
        source: &RelSession,
        t: &Transfer,
    ) -> Result<(), OwnerSessionError> {
        let c = &t.request.conversation;
        let nodes = t.messages().iter().map(|m| m.source_id.clone()).collect();
        for message in t.messages() {
            let (input, events) = source.transfer_turn(c, &message.source_id)?;
            self.session
                .archive
                .accept_turn(&mut self.container, input)?;
            for event in events {
                self.session
                    .echo
                    .put(&mut self.container, event)
                    .map_err(|e| OwnerSessionError::Record(e.to_string()))?;
            }
        }
        for episode in source.transfer_episodes(c, &nodes).values() {
            let id = self.session.archive.put_episode(
                &mut self.container,
                c,
                &episode.start_node_id,
                &episode.end_node_id,
                episode.origin,
                episode.boundary,
                episode.finalized_at_ns,
            )?;
            if id != episode.id {
                return Err(conflict());
            }
            self.admit_finalized_archive_episode(id)?;
        }
        let mapping: BTreeMap<_, _> = t
            .memories
            .iter()
            .map(|r| (MemoryId(r.source), MemoryId(r.destination)))
            .collect();
        let mut fresh = BTreeMap::new();
        let turn = self.session.rel_turn_count();
        for row in &t.memories {
            let origin = MemoryId(row.source);
            let target = MemoryId(row.destination);
            let item = source.common.memories.revision(origin, row.revision)?;
            let PayloadState::Available(body) = &item.payload else {
                return Err(conflict());
            };
            let mut draft = super::fresh_history_rewrite::draft_from(&item, body);
            draft.mutation_id = mutation(&t.request, origin);
            if let Some(reference) = &mut draft.source_ref {
                reference.owner_id = hex(&self.owner_id());
            }
            draft.parent_id = draft.parent_id.and_then(|id| mapping.get(&id).copied());
            draft.superseded_by = draft.superseded_by.and_then(|id| mapping.get(&id).copied());
            let memories = &mut self.session.common.memories;
            // Even on return, append a provenance revision reusing the immutable body.
            // This keeps pre-departure Observation citations pending until reviewed.
            let result = memories.publish(
                &mut self.container,
                Some(target),
                row.destination_revision - 1,
                draft,
            )?;
            if result.revision.record.id != target
                || result.revision.record.revision != row.destination_revision
            {
                return Err(conflict());
            }
            if let Some(state) = source
                .freshness_record_at(FreshnessMemoryId(row.source), source.rel_turn_count())?
            {
                let key = FreshnessMemoryId(row.destination);
                if !self.session.freshness.has_durable_birth(key) {
                    self.session
                        .freshness
                        .create_birth(
                            &mut self.container,
                            key,
                            turn,
                            state.admitted_at_turn.is_some(),
                        )
                        .map_err(OwnerSessionError::Record)?;
                }
                fresh.insert(key, state);
            }
        }
        self.copy_moved_links(source, t)?;
        if !fresh.is_empty() {
            let key = format!("move:{}", hex(&t.receipt.import_key));
            let store = &mut self.session.freshness;
            if store.historical_snapshot(&key).is_none() {
                let mut records = store.records().map_err(OwnerSessionError::Record)?;
                for (id, incoming) in fresh {
                    let row = records.get_mut(&id).ok_or_else(conflict)?;
                    if let Some(start) = row.admitted_at_turn {
                        row.score = incoming.score;
                        row.accounted_turn =
                            Some(turn - (turn - start) % store.policy().decay_turns_per_point);
                    }
                }
                store
                    .append_historical_snapshot(
                        &mut self.container,
                        reliquary_freshness_store::HistoricalFreshnessSnapshot {
                            owner_uuid: t.request.destination,
                            import_id: key,
                            base_cut: turn,
                            settlement_cut: turn,
                            journal_entries_included: 0,
                            evidence_digest: t.digest,
                            records,
                            archive_timeline: true,
                        },
                    )
                    .map_err(OwnerSessionError::Record)?;
            }
        }
        self.container.sync()?;
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        self.session
            .common
            .refresh_dream_index(&mapping.values().copied().collect::<Vec<_>>())?;
        Ok(())
    }
}
fn mutation(request: &MoveRequest, id: MemoryId) -> String {
    format!("move:{}:{}", request.id, hex(&id.0))
}

impl RelSession {
    fn transfer_episodes(
        &self,
        c: &str,
        nodes: &BTreeSet<String>,
    ) -> BTreeMap<EpisodeId, reliquary_archive::Episode> {
        self.archive
            .episodes()
            .into_iter()
            .filter(|e| {
                e.conversation_id == c
                    && nodes.contains(&e.start_node_id)
                    && nodes.contains(&e.end_node_id)
                    && !self.archive.episode_source_removed(e.id)
            })
            .map(|e| (e.id, e))
            .collect()
    }

    fn transfer_turn(
        &self,
        c: &str,
        uid: &str,
    ) -> Result<(TurnInput, Vec<reliquary_archive::EchoEvent>), OwnerSessionError> {
        if self.archive_source_removed(c, uid) {
            return Err(conflict());
        }
        let t = self.archive.resolved_turn(c, uid)?.ok_or_else(conflict)?;
        let attachments = self
            .archive
            .files_for_source(c, uid)?
            .into_iter()
            .map(|a| {
                if a.project_reference.is_some() {
                    return Err(conflict());
                }
                Ok(AttachmentInput {
                    filename: a.filename,
                    mime_type: a.mime_type,
                    bytes: a.bytes,
                })
            })
            .collect::<Result<_, _>>()?;
        Ok((
            TurnInput {
                id: uid.to_owned(),
                conversation_id: c.to_owned(),
                parent_id: self
                    .archive
                    .node(c, uid)
                    .ok_or_else(conflict)?
                    .parent_id
                    .clone(),
                role: t.role,
                principal_id: t.principal_id,
                timestamp_ns: t.timestamp_ns,
                content: t.content,
                attachments,
                project_attachments: vec![],
            },
            self.echo_for_turn(c, uid)?,
        ))
    }
}
