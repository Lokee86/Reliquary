//! A move never edits an old receipt or reverses a terminal removal.
use super::*;
use crate::{ImportedConversation, ImportedMessage};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(crate) const MARKER: &[u8; 8] = b"RELMOV01";

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveRequest {
    pub id: String,
    pub namespace: String,
    pub source_id: String,
    pub conversation: String,
    pub source: [u8; 16],
    pub destination: [u8; 16],
    pub head: [u8; 32],
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovedMemory {
    pub origin: ([u8; 16], [u8; 32]),
    pub source: [u8; 32],
    pub revision: u64,
    pub destination: [u8; 32],
    pub destination_revision: u64,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MoveWork {
    /// The source import hands its exclusive writer reservation to this move.
    pub open_import: bool,
    pub pending: Vec<PendingExtraction>,
    pub settled: BTreeSet<[u8; 32]>,
    pub completed_episodes: BTreeSet<[u8; 32]>,
    pub retentions: Vec<MovedRetention>,
    /// Opaque source revisions. Foreign excerpts and anchors stay at the source.
    pub split: Vec<([u8; 32], u64)>,
    pub reextract: BTreeSet<String>,
}

impl MoveWork {
    fn empty(&self) -> bool {
        *self == Self::default()
    }
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MovedRetention {
    pub request: [u8; 32],
    pub episode: [u8; 32],
    pub node: String,
    pub saved: Option<([u8; 16], [u8; 32], u64)>,
}
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PendingExtraction {
    pub checkpoint: Option<[u8; 32]>,
    pub held: bool,
    pub episode: [u8; 32],
    pub retention: Option<([u8; 32], String, Option<[u8; 16]>)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Transfer {
    pub request: MoveRequest,
    pub histories: [[u8; 32]; 2],
    pub lineage: Vec<String>,
    pub branch: String,
    pub shared: BTreeSet<String>,
    pub receipt: ImportReceipt,
    pub digest: [u8; 32],
    pub memories: Vec<MovedMemory>,
    #[serde(default, skip_serializing_if = "MoveWork::empty")]
    pub work: MoveWork,
    pub fragments: Vec<([u8; 32], [u8; 32])>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum MovePhase {
    Prepare,
    Depart,
    Activate,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct MovePublication {
    pub version: u64,
    pub phase: MovePhase,
    pub transfer: Transfer,
}

fn invalid() -> ArchiveError {
    ArchiveError::InvalidField("invalid conversation move")
}

impl Transfer {
    pub fn messages(&self) -> &[ImportedMessage] {
        &self.receipt.conversations[0].messages
    }
    pub fn leaf(&self) -> Option<&str> {
        self.messages().last().and_then(|m| m.node_id.as_deref())
    }
    fn key(&self) -> Result<[u8; 32], ArchiveError> {
        let mut digest = Sha256::new();
        digest.update(b"reliquary/conversation-move/v1\0");
        digest.update(
            serde_json::to_vec(&(
                &self.request,
                self.histories,
                &self.lineage,
                &self.branch,
                &self.shared,
                self.digest,
                &self.memories,
                &self.fragments,
                &self.receipt.conversations,
                self.receipt.copied_source_phy,
            ))
            .map_err(|_| invalid())?,
        );
        if !self.work.empty() {
            digest.update(serde_json::to_vec(&self.work).map_err(|_| invalid())?);
        }
        Ok(digest.finalize().into())
    }
    pub fn seal(&mut self, digest: [u8; 32]) -> Result<(), ArchiveError> {
        self.digest = digest;
        let key = self.key()?;
        self.receipt.import_key = key;
        self.receipt.source_digest = key;
        self.receipt.receipt_digest = import_receipt_digest(&self.receipt)?;
        Ok(())
    }
}
impl Archive {
    pub fn live_episode_due(&self, id: crate::EpisodeId) -> bool {
        self.episode(id).is_some_and(|episode| {
            episode.origin == crate::EpisodeOrigin::Live
                && !self.episode_source_removed(id)
                && !self.last_move(&episode.conversation_id).is_some_and(|m| {
                    m.phase == MovePhase::Activate
                        && m.transfer.work.completed_episodes.contains(&id.0)
                })
        })
    }

    pub fn moves(&self) -> &[MovePublication] {
        &self.moves
    }
    pub fn last_move(&self, conversation: &str) -> Option<&MovePublication> {
        self.moves
            .iter()
            .rev()
            .find(|r| r.transfer.request.conversation == conversation)
    }
    pub fn move_by_id(&self, id: &str) -> Option<&MovePublication> {
        self.moves
            .iter()
            .rev()
            .find(|r| r.transfer.request.id == id)
    }
    pub fn move_head(&self, key: &[u8; 32]) -> Option<&MovePublication> {
        self.moves
            .iter()
            .rev()
            .find(|r| r.phase == MovePhase::Activate && r.transfer.receipt.import_key == *key)
    }
    pub(super) fn move_removed_at(&self, c: &str, node: &str, cut: u64) -> bool {
        self.moves
            .iter()
            .rev()
            .filter(|r| r.version <= cut && r.transfer.request.conversation == c)
            .find(|r| {
                r.transfer
                    .messages()
                    .iter()
                    .any(|m| m.node_id.as_deref() == Some(node))
            })
            .is_some_and(|r| match r.phase {
                MovePhase::Activate => false,
                MovePhase::Depart => !r.transfer.shared.contains(node),
                MovePhase::Prepare => true,
            })
    }
    /// A returning transcript cannot release a Memory absent from the incoming evidence.
    pub fn moved_memory_hidden(&self, id: [u8; 32], cut: u64) -> bool {
        self.moves
            .iter()
            .rev()
            .filter(|m| m.version <= cut)
            .find_map(|m| {
                let outgoing = m.phase == MovePhase::Depart;
                if outgoing && m.transfer.work.split.iter().any(|r| r.0 == id) {
                    return Some(true);
                }
                m.transfer
                    .memories
                    .iter()
                    .any(|r| {
                        if outgoing {
                            r.source == id
                        } else {
                            r.destination == id
                        }
                    })
                    .then_some(m.phase != MovePhase::Activate)
            })
            .unwrap_or(false)
    }

    pub(super) fn blocked_turn(&self, c: &str, node: &str) -> bool {
        if let Some(last) = self.last_move(c) {
            if last.phase == MovePhase::Prepare {
                return !last
                    .transfer
                    .messages()
                    .iter()
                    .any(|m| m.node_id.as_deref() == Some(node))
                    || self.terminal_node(c, node);
            }
            if last.phase == MovePhase::Depart {
                return true;
            }
        }
        self.source_removed(c, node)
    }
    pub fn plan_move(
        &self,
        request: MoveRequest,
        histories: [[u8; 32]; 2],
    ) -> Result<Transfer, ArchiveError> {
        let c = &request.conversation;
        let head = self
            .copied_source_head(&request.namespace, &request.source_id, c, &request.head)?
            .ok_or_else(invalid)?;
        if !self.copied_source_head_is_current(c, &head) || Some(request.source) != self.owner_id {
            return Err(invalid());
        }
        let mut messages = Vec::new();
        let mut shared = BTreeSet::new();
        let mut phy = None;
        if let Some(leaf) = head.node_id {
            let mut other = BTreeSet::new();
            for branch in self
                .management_branches(c)
                .filter(|b| b.id != head.branch_id)
            {
                other.extend(
                    self.branch_path(c, &branch.leaf_node_id)?
                        .into_iter()
                        .map(|node| node.id.as_str()),
                );
            }
            for node in self.branch_path(c, &leaf)? {
                if self.source_removed(c, &node.id) {
                    return Err(invalid());
                }
                let reference = self
                    .imported_turn_reference(c, &node.id)?
                    .ok_or_else(invalid)?;
                let (receipt, conversation, message) = reference.get();
                if receipt.source_namespace != request.namespace
                    || conversation.source_id != request.source_id
                    || receipt.source_format != crate::HERMES_COPIED_SOURCE_FORMAT
                    || message.source_id != node.id
                {
                    return Err(invalid());
                }
                if other.contains(node.id.as_str()) {
                    shared.insert(node.id.clone());
                }
                if let Some(owner) = receipt.copied_source_phy {
                    if phy.replace(owner).is_some_and(|p| p != owner) {
                        return Err(invalid());
                    }
                }
                messages.push(message.clone());
            }
        }
        let mut lineage = Vec::new();
        if let Some(prev) = self.last_move(c) {
            if prev.phase != MovePhase::Activate {
                return Err(invalid());
            }
            lineage = prev.transfer.lineage.clone();
            lineage.push(prev.transfer.request.id.clone());
        }
        let receipt = ImportReceipt {
            schema_version: 1,
            owner_uuid: request.destination,
            source_namespace: request.namespace.clone(),
            source_format: crate::HERMES_COPIED_SOURCE_FORMAT.to_owned(),
            import_key: [0; 32],
            source_digest: [0; 32],
            receipt_digest: [0; 32],
            copied_source_phy: phy,
            conversations: vec![ImportedConversation {
                source_id: request.source_id.clone(),
                conversation_id: c.clone(),
                title: None,
                messages,
                branches: vec![],
            }],
        };
        Ok(Transfer {
            request,
            histories,
            lineage,
            branch: head.branch_id,
            shared,
            receipt,
            digest: [0; 32],
            memories: Vec::new(),
            work: MoveWork::default(),
            fragments: Vec::new(),
        })
    }
    pub fn check_move(&self, t: &Transfer, phase: MovePhase) -> Result<(), ArchiveError> {
        let q = &t.request;
        let c = &q.conversation;
        let [row] = t.receipt.conversations.as_slice() else {
            return Err(invalid());
        };
        if q.id.is_empty()
            || q.id.len() > 128
            || q.source == q.destination
            || q.namespace != t.receipt.source_namespace
            || row.source_id != q.source_id
            || row.conversation_id != *c
            || t.receipt.owner_uuid != q.destination
            || t.receipt.source_format != crate::HERMES_COPIED_SOURCE_FORMAT
            || self.conversation_tombstones.contains_key(c)
            || t.key()? != t.receipt.import_key
            || t.receipt.source_digest != t.receipt.import_key
            || import_receipt_digest(&t.receipt)? != t.receipt.receipt_digest
            || t.lineage.contains(&q.id)
        {
            return Err(invalid());
        }
        let mut targets = BTreeSet::new();
        let mut origins = BTreeSet::new();
        if t.memories
            .windows(2)
            .any(|rows| rows[0].source >= rows[1].source)
            || t.memories.iter().any(|r| {
                r.revision == 0
                    || r.destination_revision == 0
                    || !targets.insert(r.destination)
                    || !origins.insert(r.origin)
            })
        {
            return Err(invalid());
        }
        let mut pending = BTreeSet::new();
        if !t.work.settled.is_subset(&targets)
            || t.work
                .reextract
                .iter()
                .any(|node| !t.messages().iter().any(|m| &m.source_id == node))
            || t.work.pending.iter().any(|e| {
                !pending.insert(e.episode)
                    || e.retention.as_ref().is_some_and(|(_, node, phy)| {
                        phy.is_some() && *phy != t.receipt.copied_source_phy
                            || !t.messages().iter().any(|m| &m.source_id == node)
                    })
            })
        {
            return Err(invalid());
        }
        if phase != MovePhase::Activate && self.move_by_id(&q.id).is_some() {
            return Err(invalid());
        }
        if phase == MovePhase::Depart {
            let mut planned = self.plan_move(q.clone(), t.histories)?;
            planned.memories = t.memories.clone();
            planned.fragments = t.fragments.clone();
            planned.work = t.work.clone();
            planned.seal(t.digest)?;
            if planned != *t {
                return Err(invalid());
            }
            return Ok(());
        }
        if self.owner_id != Some(q.destination)
            || self.import_receipts.contains_key(&t.receipt.import_key)
        {
            return Err(invalid());
        }
        if phase == MovePhase::Prepare {
            match self.last_move(c) {
                Some(last)
                    if last.phase == MovePhase::Depart
                        && t.lineage.contains(&last.transfer.request.id)
                        && last.transfer.request.namespace == q.namespace => {}
                None if !self.turns.contains_conversation(c) => {}
                _ => return Err(invalid()),
            }
            if t.messages().iter().any(|m| {
                m.node_id.as_ref() != Some(&m.source_id) || self.terminal_node(c, &m.source_id)
            }) {
                return Err(invalid());
            }
        } else {
            if !self
                .last_move(c)
                .is_some_and(|last| last.phase == MovePhase::Prepare && last.transfer == *t)
            {
                return Err(invalid());
            }
            self.validate_import_receipt(&t.receipt)?;
            let mut parent = None;
            for m in t.messages() {
                let node = self.require_node(c, &m.source_id)?;
                if node.parent_id.as_ref() != parent {
                    return Err(invalid());
                }
                parent = Some(&m.source_id);
            }
        }
        Ok(())
    }

    pub fn publish_move(
        &mut self,
        container: &mut Container,
        t: &Transfer,
        phase: MovePhase,
    ) -> Result<(), ArchiveError> {
        self.bind_container(container)?;
        if !matches!(
            container.version(),
            reliquary_container::REL_2_2 | reliquary_container::FOREIGN_2_3
        ) {
            return Err(invalid());
        }
        self.check_move(t, phase)?;
        let version = self.next_archive_version()?;
        let record = MovePublication {
            version,
            phase,
            transfer: t.clone(),
        };
        let mut bytes = MARKER.to_vec();
        bytes.extend(serde_json::to_vec(&record).map_err(|_| invalid())?);
        let coordinate = ArchivePublicationCoordinate {
            archive_version: version,
            global_version: container
                .latest_version()
                .checked_add(1)
                .ok_or_else(invalid)?,
            transaction_time_ns: None,
            bound_reservation: false,
        };
        self.check_publication(container, version, Some(coordinate))?;
        self.persist_applying(container, Some(coordinate), &bytes)?;
        self.apply_move(record);
        Ok(())
    }

    pub(super) fn replay_move(
        &mut self,
        container: &Container,
        body: &[u8],
    ) -> Result<(), ArchiveError> {
        if !matches!(
            container.version(),
            reliquary_container::REL_2_2 | reliquary_container::FOREIGN_2_3
        ) {
            return Err(invalid());
        }
        let record: MovePublication = serde_json::from_slice(body).map_err(|_| invalid())?;
        if self.next_archive_version()? != record.version
            || serde_json::to_vec(&record).map_err(|_| invalid())? != body
        {
            return Err(invalid());
        }
        self.check_move(&record.transfer, record.phase)?;
        self.apply_move(record);
        Ok(())
    }

    fn apply_move(&mut self, record: MovePublication) {
        let t = &record.transfer;
        let key = (t.request.conversation.clone(), t.branch.clone());
        self.archive_version = record.version;
        self.copied_sources.removal_version = record.version;
        if record.phase == MovePhase::Activate {
            if let Some(leaf) = t.leaf() {
                let branch = Branch {
                    conversation_id: key.0.clone(),
                    id: key.1.clone(),
                    leaf_node_id: leaf.to_owned(),
                    canonical: true,
                };
                self.branch_history
                    .push((record.version, BranchRevision::new(&branch, None, &[])));
                self.branches.insert(key, branch);
            } else {
                self.branches.remove(&key);
            }
        } else if record.phase == MovePhase::Depart {
            self.branches.remove(&key);
        }
        self.moves.push(record);
    }
}
