//! Resume only work whose evidence survived. A move never makes model calls.
use super::*;
use reliquary_archive::{Episode, EpisodeBoundary, EpisodeOrigin, PendingExtraction};
use reliquary_insomnia_store::{InsomniaWorkState, MemoryRetention};
use reliquary_memory_core::MemoryRecord;
type Result<T> = std::result::Result<T, OwnerSessionError>;

impl RelWriter {
    pub(super) fn check_move_source(&self, q: &MoveRequest) -> Result<()> {
        self.session.ensure_write_certain()?;
        if self.session.imports.has_parked() || self.session.imports.has_background_imports() {
            return Err(conflict());
        }
        if let Some(start) = self.session.imports.open_epoch() {
            if start.format_version != 2
                || start.source_format != reliquary_archive::HERMES_COPIED_SOURCE_FORMAT
                || start.source_namespace != q.namespace
                || start.import_key != hex(&q.head)
                || self.session.native_import_receipt_digest(&q.head).is_none()
            {
                return Err(conflict());
            }
        } else if self.session.archive.move_by_id(&q.id).is_none()
            && self
                .session
                .copied_source_head(&q.namespace, &q.source_id, &q.conversation, &q.head)?
                .is_none()
        {
            return Err(conflict());
        }
        Ok(())
    }

    pub(super) fn release_import(&mut self, t: &Transfer) -> Result<()> {
        // Invalidate in-flight claims before this owner can ever receive the
        // same live range again. Preserve the checkpoint for exact retries.
        for pending in &t.work.pending {
            let id = WorkEpisodeId(pending.episode);
            if let Some(work) = self.session.insomnia.work(id)
                && let Some(token) = work.lease_token
            {
                let at = work.updated_at_ns;
                let payload = work.held_payload.clone();
                let deferred = self.session.insomnia.defer_unreconciled_attempt(
                    &mut self.container,
                    id,
                    token,
                    at,
                    at.checked_add(1).ok_or_else(conflict)?,
                    "Conversation moved".into(),
                    payload,
                );
                self.finish_insomnia_write(deferred)?;
            }
        }
        if !t.work.open_import {
            return Ok(());
        }
        let Some(id) = self.session.open_native_import_id().map(str::to_owned) else {
            return Ok(());
        };
        self.check_move_source(&t.request)?;
        if let Err(err) =
            self.session
                .imports
                .depart(&mut self.container, &id, t.receipt.import_key)
        {
            self.session.write_poisoned = true;
            return Err(OwnerSessionError::Record(err));
        }
        self.session.writer_lease_proof = self.container.writer_lease_proof();
        super::super::dream_pairs::retire_import(&mut self.session.common.dream_pairs.fixed, &id);
        self.session.clear_active_import_source();
        self.verified_dream_import = None;
        Ok(())
    }

    pub(super) fn finish_handoff(&mut self, to: &mut Self, t: &Transfer) -> Result<()> {
        // Both owner locks still held. Exact retries reuse Episode IDs and queue entries.
        let c = &t.request.conversation;
        for pending in &t.work.pending {
            let ep = to
                .session
                .archive
                .episode(EpisodeId(pending.episode))
                .ok_or_else(conflict)?
                .clone();
            let id =
                to.queue_extraction(c, &ep.start_node_id, &ep.end_node_id, ep.source_through_ns)?;
            if let Some((request_id, node_id, phy)) = &pending.retention {
                let principal = to
                    .session
                    .archive
                    .node(c, node_id)
                    .and_then(|n| n.principal_id.clone())
                    .ok_or_else(conflict)?;
                let request = MemoryRetention {
                    request_id: to.session.moved_retention_key(*request_id),
                    node_id: node_id.clone(),
                    phy: *phy,
                    history_generation: to.session.history_generation,
                    native_branch: Some(t.branch.clone()),
                    copied_source: None,
                };
                to.queue_memory_retention(id, request, &principal, ep.finalized_at_ns)?;
            }
            if pending.checkpoint.is_some() || pending.held {
                let work = self
                    .session
                    .insomnia
                    .work(WorkEpisodeId(pending.episode))
                    .ok_or_else(conflict)?;
                let bytes = work.held_payload.as_deref();
                if bytes.map(|p| <[u8; 32]>::from(Sha256::digest(p))) != pending.checkpoint {
                    return Err(conflict());
                }
                let checkpoint =
                    bytes.and_then(|payload| portable_checkpoint(payload, t, pending.episode, id));
                to.resume_extraction(id, ep.finalized_at_ns, checkpoint, pending.held)?;
            }
        }
        for node in &t.work.reextract {
            to.queue_anchor(c, node)?;
        }
        let mut local = BTreeSet::new();
        for (id, rev) in &t.work.split {
            let row = self.session.common.memories.revision(MemoryId(*id), *rev)?;
            local.extend(self.session.extraction_anchors(&row.record)?);
        }
        for (chat, node) in local {
            if !self.session.archive_source_removed(&chat, &node) {
                self.queue_anchor(&chat, &node)?;
            }
        }
        to.index_move(&self.session, t)
    }

    fn resume_extraction(
        &mut self,
        id: EpisodeId,
        at: i64,
        checkpoint: Option<Vec<u8>>,
        held: bool,
    ) -> Result<()> {
        if checkpoint.is_none() && !held {
            return Ok(());
        }
        let key = WorkEpisodeId(id.0);
        let work = self.session.insomnia.work(key).ok_or_else(conflict)?;
        let at = match work.state {
            InsomniaWorkState::Pending => at,
            InsomniaWorkState::Failed
                if work.last_error.as_deref() == Some("Conversation moved") =>
            {
                work.retry_after_ns.unwrap_or(at).max(at)
            }
            _ => return Ok(()),
        };
        // A short local lease installs the saved extraction using normal journal
        // transitions. Never carry the old writer's token into the destination.
        let claim = self.session.insomnia.claim_episode(
            &mut self.container,
            key,
            "conversation-move",
            at,
            2,
        );
        let token = self
            .finish_insomnia_write(claim)?
            .lease_token
            .ok_or_else(conflict)?;
        if held {
            let result = self.session.insomnia.hold_with_payload(
                &mut self.container,
                key,
                token,
                at,
                "Transferred held extraction".into(),
                checkpoint,
            );
            self.finish_insomnia_write(result)?;
        } else if let Some(payload) = checkpoint {
            let result = self.session.insomnia.checkpoint_payload(
                &mut self.container,
                key,
                token,
                at,
                payload,
            );
            self.finish_insomnia_write(result)?;
        }
        Ok(())
    }

    fn queue_anchor(&mut self, c: &str, node: &str) -> Result<()> {
        let Some(turn) = self.session.archive.node(c, node) else {
            return Ok(());
        };
        let now = turn.timestamp_ns;
        self.queue_extraction(c, node, node, now)?;
        Ok(())
    }
    fn queue_extraction(&mut self, c: &str, start: &str, end: &str, at: i64) -> Result<EpisodeId> {
        let id = self.finalize_episode(
            c,
            start,
            end,
            EpisodeOrigin::Live,
            EpisodeBoundary::MoveExtraction,
            at,
        )?;
        let order = self
            .session
            .insomnia
            .accepted_order(WorkEpisodeId(id.0))
            .cloned()
            .ok_or_else(conflict)?;
        let queued =
            self.session
                .insomnia
                .queue(&mut self.container, order, InsomniaPriority::Live, at);
        self.finish_insomnia_write(queued)?;
        Ok(id)
    }
}

impl RelSession {
    /// Reject arbitrary owner processing through a forged or stale host receipt.
    pub fn moved_work_destination(
        &self,
        namespace: &str,
        conversation: &str,
        id: &str,
    ) -> Option<Option<[u8; 16]>> {
        let m = self.archive.move_by_id(id)?;
        let t = &m.transfer;
        if t.request.namespace != namespace || t.request.conversation != conversation {
            return None;
        }
        match m.phase {
            MovePhase::Activate
                if self.archive.last_move(conversation) == Some(m)
                    && self.archive.conversation_tombstone(conversation).is_none()
                    && (!t.work.pending.is_empty()
                        || !t.work.reextract.is_empty()
                        || t.work.settled.len() < t.memories.len()) =>
            {
                Some(t.receipt.copied_source_phy)
            }
            MovePhase::Depart if !t.work.split.is_empty() => Some(None),
            _ => None,
        }
    }

    pub(super) fn extraction_anchors(
        &self,
        record: &MemoryRecord,
    ) -> Result<BTreeSet<(String, String)>> {
        let typed = record.source_ref.as_ref();
        let mut result = BTreeSet::new();
        for (chat, node) in [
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
            if let (Some(c), Some(n)) = (chat, node) {
                result.insert((c.clone(), n.clone()));
            }
        }
        // A model can cite another conversation as its authority. In that
        // case content_source and the Episode's initiating turn are distinct.
        for (ep, node) in [
            (record.source_episode_id, record.source_node_id.as_deref()),
            (
                typed.map(|r| r.source_episode_id),
                typed.map(|r| r.source_node_id.as_str()),
            ),
        ] {
            let Some(ep) = ep else { continue };
            let id = EpisodeId(ep);
            let episode = self.archive.episode(id).ok_or_else(conflict)?;
            let nodes = self.archive.episode_node_ids(id)?.ok_or_else(conflict)?;
            if let Some(node) = node {
                if !nodes.contains(&node) {
                    return Err(conflict());
                }
                result.insert((episode.conversation_id.clone(), node.to_owned()));
            } else if result.is_empty() {
                result.extend(
                    nodes
                        .into_iter()
                        .map(|n| (episode.conversation_id.clone(), n.to_owned())),
                );
            }
        }
        Ok(result)
    }

    // The public request ID stays in the manifest. On a return before
    // completion, its old import binding is immutable. Use a distinct local
    // journal key for the live attempt and resolve receipts through the move.
    pub(in crate::session) fn moved_retention_key(&self, id: [u8; 32]) -> [u8; 32] {
        if self
            .insomnia
            .retention_work(id)
            .is_some_and(|w| w.is_import_work())
        {
            let mut key = Sha256::new();
            key.update(b"reliquary/moved-retention/v1\0");
            key.update(self.owner_id());
            key.update(id);
            key.finalize().into()
        } else {
            id
        }
    }

    fn public_request_id(&self, chat: &str, key: [u8; 32]) -> [u8; 32] {
        self.archive
            .last_move(chat)
            .filter(|m| m.phase == MovePhase::Activate)
            .and_then(|m| {
                m.transfer
                    .work
                    .pending
                    .iter()
                    .filter_map(|p| p.retention.as_ref())
                    .find(|(id, _, _)| self.moved_retention_key(*id) == key)
            })
            .map_or(key, |r| r.0)
    }

    pub(super) fn plan_retentions(
        &self,
        t: &mut Transfer,
        episodes: &BTreeMap<EpisodeId, Episode>,
    ) -> Result<()> {
        use super::super::memory_retention::MemoryRetentionStatus;
        let mut requests = BTreeMap::new();
        if let Some(m) = self.archive.last_move(&t.request.conversation) {
            for r in &m.transfer.work.retentions {
                if episodes.contains_key(&EpisodeId(r.episode)) {
                    requests.insert(r.request, (r.episode, r.node.clone()));
                }
            }
        }
        for id in episodes.keys() {
            if let Some(r) = self
                .insomnia
                .work(WorkEpisodeId(id.0))
                .and_then(|w| w.retention.as_ref())
            {
                let public = self.public_request_id(&t.request.conversation, r.request_id);
                if r.copied_source.is_none() {
                    requests.insert(public, (id.0, r.node_id.clone()));
                } else {
                    requests.entry(public).or_insert((id.0, r.node_id.clone()));
                }
            }
        }
        for (request, (episode, node)) in requests {
            let chat = &t.request.conversation;
            let principal = self
                .archive
                .node(chat, &node)
                .and_then(|n| n.principal_id.as_deref())
                .ok_or_else(conflict)?;
            let saved = match self.memory_retention_status(request, principal, Some(chat)) {
                Some(MemoryRetentionStatus::Saved { memory }) if memory.owner == self.owner_id => t
                    .memories
                    .iter()
                    .find(|m| m.source == memory.id)
                    .map(|m| (t.request.destination, m.destination, m.destination_revision)),
                Some(MemoryRetentionStatus::Saved { memory })
                    if Some(memory.owner) == t.receipt.copied_source_phy =>
                {
                    Some((memory.owner, memory.id, memory.revision))
                }
                Some(MemoryRetentionStatus::Unresolved) => None,
                _ => continue,
            };
            t.work.retentions.push(reliquary_archive::MovedRetention {
                request,
                episode,
                node,
                saved,
            });
        }
        Ok(())
    }

    pub(super) fn plan_extraction(
        &self,
        t: &mut Transfer,
        episodes: &BTreeMap<EpisodeId, Episode>,
    ) -> Result<()> {
        let epoch = self.imports.open_epoch();
        t.work.open_import = epoch.is_some_and(|e| self.imports.settlement(&e.import_id).is_none());
        let mut covered = BTreeSet::new();
        if let Some(m) = self.archive.last_move(&t.request.conversation) {
            t.work.completed_episodes.extend(
                m.transfer
                    .work
                    .completed_episodes
                    .iter()
                    .copied()
                    .filter(|id| episodes.contains_key(&EpisodeId(*id))),
            );
        }
        for (id, ep) in episodes {
            let Some(work) = self.insomnia.work(WorkEpisodeId(id.0)) else {
                continue;
            };
            if matches!(
                work.state,
                InsomniaWorkState::Complete | InsomniaWorkState::Terminal
            ) {
                t.work.completed_episodes.insert(id.0);
                continue;
            }
            if t.work.completed_episodes.contains(&id.0)
                || (!work.is_import_work() && ep.boundary != EpisodeBoundary::MoveExtraction)
            {
                continue;
            }
            if work.is_import_work()
                && (!t.work.open_import
                    || !self.native_import_source_contains(
                        &epoch.ok_or_else(conflict)?.import_id,
                        &ep.conversation_id,
                        &ep.start_node_id,
                    )?)
            {
                continue;
            }
            if !covered.insert((&ep.start_node_id, &ep.end_node_id)) {
                continue;
            }
            let retention = work.retention.as_ref().map(|r| {
                (
                    self.public_request_id(&ep.conversation_id, r.request_id),
                    r.node_id.clone(),
                    r.phy,
                )
            });
            let checkpoint = work
                .held_payload
                .as_deref()
                .map(|bytes| Sha256::digest(bytes).into());
            let held = work.state == InsomniaWorkState::Held;
            t.work.pending.push(PendingExtraction {
                episode: id.0,
                retention,
                checkpoint,
                held,
            });
        }
        Ok(())
    }
}

/// Only the exact extraction envelope for this Episode and its authorized
/// passages can cross. A checkpoint with outside evidence requires local work.
fn portable_checkpoint(
    bytes: &[u8],
    t: &Transfer,
    prior: [u8; 32],
    id: EpisodeId,
) -> Option<Vec<u8>> {
    use serde_json::{Value, json};
    let mut cp: Value = serde_json::from_slice(bytes).ok()?;
    let local = |row: &Value| {
        row["conversation_id"] == t.request.conversation
            && t.messages().iter().any(|m| row["node_id"] == m.source_id)
    };
    if cp["version"] != 1
        || cp["episode"] != json!(prior)
        || cp["owner"] != json!(t.request.source)
        || cp["destination"] != json!(t.receipt.copied_source_phy)
        || !cp["evidence"].as_array()?.iter().all(local)
        || !cp["extraction"]["candidates"]
            .as_array()?
            .iter()
            .all(|candidate| {
                t.messages()
                    .iter()
                    .any(|m| candidate["source_node_id"] == m.source_id)
                    && ["authority_source", "grounding_source"]
                        .iter()
                        .all(|k| candidate[*k].is_null() || local(&candidate[*k]))
            })
    {
        return None;
    }
    cp["owner"] = json!(t.request.destination);
    cp["episode"] = json!(id.0);
    serde_json::to_vec(&cp).ok()
}
