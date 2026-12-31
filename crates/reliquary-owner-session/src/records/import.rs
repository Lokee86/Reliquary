use super::import_settlement::{self, valid_digest};
use super::{
    ImportComplete, ImportEpochStatus, ImportFreshnessSettlement, ImportStart, ImportWatermarks,
};
use reliquary_container::Container;
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;

pub(crate) const MOVE_MAGIC: &[u8; 8] = b"RELIEPM2";
const START_MAGIC_V1: &[u8; 8] = b"RELIEPS1";
const COMPLETE_MAGIC_V1: &[u8; 8] = b"RELIEPC1";
const START_MAGIC: &[u8; 8] = b"RELIEPS2";
const COMPLETE_MAGIC: &[u8; 8] = b"RELIEPC2";
pub(crate) const ARCHIVE_CLOSE_MAGIC: &[u8; 8] = b"RELIEPA2";
pub(crate) const ARCHIVE_RESUME_MAGIC: &[u8; 8] = b"RELIEPR2";

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ImportArchiveBoundary {
    pub import_id: String,
    pub receipt_digest: [u8; 32],
    pub activity_cut: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
pub(crate) struct ImportArchiveResume {
    pub import_id: String,
    pub memory_version: u64,
    pub graph_version: u64,
    pub vector_version: Option<u64>,
}

pub(crate) fn archive_close_marker(payload: &[u8]) -> Result<ImportArchiveBoundary, String> {
    decode(payload, ARCHIVE_CLOSE_MAGIC)
}

#[path = "import_foreground.rs"]
pub(crate) mod foreground;

#[path = "import_processing.rs"]
mod processing;
pub(crate) use processing::{
    ImportProcessingBinding, MAGIC as IMPORT_PROCESSING_MAGIC, processing_marker_id,
};

pub(crate) fn is_import_epoch_marker(bytes: &[u8]) -> bool {
    matches!(
        bytes.first_chunk::<8>(),
        Some(
            START_MAGIC
                | MOVE_MAGIC
                | ARCHIVE_CLOSE_MAGIC
                | ARCHIVE_RESUME_MAGIC
                | COMPLETE_MAGIC
                | START_MAGIC_V1
                | COMPLETE_MAGIC_V1
                | import_settlement::MAGIC
                | IMPORT_PROCESSING_MAGIC
                | foreground::MAGIC
        )
    )
}

#[derive(Default, serde::Serialize, serde::Deserialize)]
pub struct ImportEpochStore {
    owner: Option<[u8; 16]>,
    starts: BTreeMap<String, ImportStart>,
    completions: BTreeMap<String, ImportComplete>,
    settlements: BTreeMap<String, ImportFreshnessSettlement>,
    processing: BTreeMap<String, ImportProcessingBinding>,
    open: Option<String>,
    // Keep the source cut after resume/completion for chronological Freshness.
    #[serde(default)]
    archive_boundaries: BTreeMap<String, ImportArchiveBoundary>,
    #[serde(default)]
    parked: BTreeSet<String>,
    #[serde(default)]
    foreground: BTreeMap<String, foreground::ForegroundState>,
}

pub(crate) fn archive_close_supported_format(format: &str) -> bool {
    matches!(
        format,
        "chatgpt-mapping-text-v1" | "chatgpt-visible-normalized-v2-48h"
    )
}

impl ImportEpochStore {
    pub(crate) fn has_legacy_markers(&self) -> bool {
        self.starts.values().any(|start| start.format_version == 1)
    }

    pub(crate) fn prefix(owner: [u8; 16]) -> Self {
        Self {
            owner: Some(owner),
            ..Self::default()
        }
    }

    /// Replay one physical epoch marker into a bounded prefix projection.
    pub(crate) fn ingest_prefix(&mut self, payload: &[u8]) -> Result<(), String> {
        if payload.starts_with(MOVE_MAGIC) {
            let (id, _) = moved_epoch(payload)?;
            self.check_departure(&id)?;
            self.open = None;
            Ok(())
        } else if payload.starts_with(ARCHIVE_CLOSE_MAGIC) {
            self.ingest_archive_close(archive_close_marker(payload)?)
        } else if payload.starts_with(ARCHIVE_RESUME_MAGIC) {
            self.ingest_archive_resume(decode(payload, ARCHIVE_RESUME_MAGIC)?)
        } else if payload.starts_with(import_settlement::MAGIC) {
            self.ingest_settlement(ImportFreshnessSettlement::decode(payload)?)
        } else if payload.starts_with(foreground::MAGIC) {
            self.ingest_foreground(payload)
        } else if payload.starts_with(IMPORT_PROCESSING_MAGIC) {
            self.ingest_processing_binding(payload)
        } else if payload.starts_with(START_MAGIC) {
            self.ingest_start(decode(payload, START_MAGIC)?)
        } else if payload.starts_with(COMPLETE_MAGIC) {
            self.ingest_complete(decode(payload, COMPLETE_MAGIC)?)
        } else if payload.starts_with(START_MAGIC_V1) {
            self.ingest_start(decode(payload, START_MAGIC_V1)?)
        } else if payload.starts_with(COMPLETE_MAGIC_V1) {
            self.ingest_complete(decode(payload, COMPLETE_MAGIC_V1)?)
        } else {
            Err("unsupported import epoch marker".into())
        }
    }

    pub fn open(container: &Container) -> Result<Self, String> {
        let mut store = Self::prefix(container.owner_id());
        let mut markers = container
            .matching_physical_cursor(is_import_epoch_marker)
            .map_err(|e| e.to_string())?;
        let mut payload = Vec::new();
        while let Some(mut frame) = markers.next_frame().map_err(|e| e.to_string())? {
            payload.resize(8, 0);
            frame.read_exact(&mut payload).map_err(|e| e.to_string())?;
            if payload.starts_with(import_settlement::MAGIC) {
                let mut last_marker = frame.object().offset;
                while let Some(marker) = markers.next_frame().map_err(|e| e.to_string())? {
                    last_marker = marker.object().offset;
                }
                return Self::open_with_settlement_proof(container, last_marker);
            }
            frame.read_to_end(&mut payload).map_err(|e| e.to_string())?;
            store.ingest_prefix(&payload)?;
        }
        // Without a settlement, the epoch journal is independent of the
        // bytes of unrelated owner records, including native Archive text.
        Ok(store)
    }

    fn open_with_settlement_proof(container: &Container, last_marker: u64) -> Result<Self, String> {
        let mut store = Self::prefix(container.owner_id());
        let mut prefix_hash = import_settlement::prefix_hasher();
        let mut frames = container.physical_cursor().map_err(|e| e.to_string())?;
        let mut buffer = vec![0; import_settlement::PREFIX_BUFFER_BYTES];
        let mut payload = Vec::new();
        while let Some(mut frame) = frames.next_frame().map_err(|e| e.to_string())? {
            let object = frame.object();
            let mut marker = [0; 8];
            let prefix = &mut marker[..object.length.min(8) as usize];
            frame.read_exact(prefix).map_err(|e| e.to_string())?;
            if is_import_epoch_marker(prefix) {
                payload.clear();
                payload.extend_from_slice(prefix);
                frame.read_to_end(&mut payload).map_err(|e| e.to_string())?;
                if prefix.starts_with(import_settlement::MAGIC) {
                    let settlement = ImportFreshnessSettlement::decode(&payload)?;
                    let expected = format!("{:x}", prefix_hash.clone().finalize());
                    if settlement.prefix_digest != expected {
                        return Err("import settlement physical source prefix mismatch".into());
                    }
                    store.ingest_settlement(settlement)?;
                } else {
                    store.ingest_prefix(&payload)?;
                }
                import_settlement::push_frame(&mut prefix_hash, &payload);
            } else {
                if store
                    .open
                    .as_ref()
                    .is_some_and(|id| store.settlements.contains_key(id))
                {
                    return Err("import mutation followed settlement before completion".into());
                }
                import_settlement::push_streamed_frame(
                    &mut prefix_hash,
                    prefix,
                    &mut frame,
                    &mut buffer,
                )?;
            }
            if object.offset == last_marker
                && !store
                    .open
                    .as_ref()
                    .is_some_and(|id| store.settlements.contains_key(id))
            {
                break;
            }
        }
        Ok(store)
    }

    fn check_departure(&self, id: &str) -> Result<(), String> {
        if !self.open_epoch().is_some_and(|e| {
            e.import_id == id
                && e.format_version == 2
                && e.source_format == reliquary_archive::HERMES_COPIED_SOURCE_FORMAT
        }) || self.settlements.contains_key(id)
        {
            return Err("invalid copied import departure".into());
        }
        Ok(())
    }

    /// A move releases this one epoch without issuing a completion or Freshness receipt.
    pub(crate) fn depart(
        &mut self,
        container: &mut Container,
        id: &str,
        key: [u8; 32],
    ) -> Result<(), String> {
        self.check_owner(container)?;
        self.check_departure(id)?;
        let bytes = encode(MOVE_MAGIC, &(id, key))?;
        container.append(&bytes).map_err(|e| e.to_string())?;
        container.sync().map_err(|e| e.to_string())?;
        self.open = None;
        Ok(())
    }

    pub fn has_parked(&self) -> bool {
        !self.parked.is_empty()
    }

    pub fn is_parked(&self, id: &str) -> bool {
        self.parked.contains(id)
    }

    pub(crate) fn archive_boundary(&self, id: &str) -> Option<&ImportArchiveBoundary> {
        self.archive_boundaries.get(id)
    }

    pub(crate) fn first_parked(&self) -> Option<&str> {
        self.parked
            .iter()
            .min_by_key(|id| self.starts[*id].pre.archive_version)
            .map(String::as_str)
    }

    pub(crate) fn append_archive_close(
        &mut self,
        container: &mut Container,
        boundary: ImportArchiveBoundary,
    ) -> Result<(), String> {
        self.check_owner(container)?;
        self.check_archive_close(&boundary)?;
        let bytes = encode(ARCHIVE_CLOSE_MAGIC, &boundary)?;
        container.append(&bytes).map_err(|e| e.to_string())?;
        container.sync().map_err(|e| e.to_string())?;
        self.ingest_archive_close(boundary)
    }

    pub(crate) fn check_archive_close(
        &self,
        boundary: &ImportArchiveBoundary,
    ) -> Result<(), String> {
        let id = &boundary.import_id;
        if self.open.as_ref() != Some(id)
            || self.archive_boundaries.contains_key(id)
            || self.processing.contains_key(id)
            || self.settlements.contains_key(id)
            || !self.starts.get(id).is_some_and(|start| {
                start.format_version == 2 && archive_close_supported_format(&start.source_format)
            })
            || boundary.activity_cut == 0
        {
            return Err("archive close requires a staged unprocessed native file import".into());
        }
        Ok(())
    }

    fn ingest_archive_close(&mut self, boundary: ImportArchiveBoundary) -> Result<(), String> {
        self.check_archive_close(&boundary)?;
        let id = boundary.import_id.clone();
        self.archive_boundaries.insert(id.clone(), boundary);
        self.parked.insert(id);
        self.open = None;
        Ok(())
    }

    pub(crate) fn append_archive_resume(
        &mut self,
        container: &mut Container,
        resume: ImportArchiveResume,
    ) -> Result<(), String> {
        self.check_owner(container)?;
        self.check_archive_resume(&resume)?;
        let bytes = encode(ARCHIVE_RESUME_MAGIC, &resume)?;
        container.append(&bytes).map_err(|e| e.to_string())?;
        container.sync().map_err(|e| e.to_string())?;
        self.ingest_archive_resume(resume)
    }

    pub(crate) fn check_archive_resume(&self, resume: &ImportArchiveResume) -> Result<(), String> {
        let start = self
            .starts
            .get(&resume.import_id)
            .ok_or("unknown deferred import")?;
        if self.open.is_some()
            || self.first_parked() != Some(resume.import_id.as_str())
            || resume.memory_version < start.pre.memory_version
            || resume.graph_version < start.pre.graph_version
            || !optional_watermark_monotone(start.pre.vector_version, resume.vector_version)
        {
            return Err(
                "resume the earliest archive-closed batch with no other active import".into(),
            );
        }
        Ok(())
    }

    fn ingest_archive_resume(&mut self, resume: ImportArchiveResume) -> Result<(), String> {
        self.check_archive_resume(&resume)?;
        // The original Archive/global coordinates and source identity remain
        // unchanged. Earlier queued batches may have published Memories and
        // graph changes since this source was staged.
        let start = self.starts.get_mut(&resume.import_id).expect("checked");
        start.pre.memory_version = resume.memory_version;
        start.pre.graph_version = resume.graph_version;
        start.pre.vector_version = resume.vector_version;
        self.parked.remove(&resume.import_id);
        self.open = Some(resume.import_id);
        Ok(())
    }

    pub fn append_start(
        &mut self,
        container: &mut Container,
        start: ImportStart,
    ) -> Result<(), String> {
        self.check_owner(container)?;
        self.validate_start(&start)?;
        if start.format_version != 2 {
            return Err("new import starts require the current clock contract".into());
        }
        if self.open.is_some() {
            return Err("another import epoch is open".into());
        }
        if self.starts.contains_key(&start.import_id) {
            return Err("import start already exists".into());
        }
        let bytes = encode(START_MAGIC, &start)?;
        container.append(&bytes).map_err(|e| e.to_string())?;
        container.sync().map_err(|e| e.to_string())?;
        self.ingest_start(start)
    }

    pub fn append_settlement(
        &mut self,
        container: &mut Container,
        settlement: ImportFreshnessSettlement,
    ) -> Result<bool, String> {
        self.check_owner(container)?;
        if let Some(previous) = self.settlements.get(&settlement.import_id) {
            return if previous == &settlement {
                Ok(false)
            } else {
                Err("conflicting import Freshness settlement".into())
            };
        }
        self.validate_settlement(&settlement)?;
        if settlement.prefix_digest != import_settlement::source_prefix_digest(container)? {
            return Err("import settlement source prefix changed".into());
        }
        let bytes = settlement.encode()?;
        container.append(&bytes).map_err(|e| e.to_string())?;
        container.sync().map_err(|e| e.to_string())?;
        self.ingest_settlement(settlement)?;
        Ok(true)
    }

    pub fn settlement(&self, id: &str) -> Option<&ImportFreshnessSettlement> {
        self.settlements.get(id)
    }

    /// Returns false for an identical already accepted receipt.
    pub fn append_complete(
        &mut self,
        container: &mut Container,
        complete: ImportComplete,
    ) -> Result<bool, String> {
        self.check_owner(container)?;
        if let Some(previous) = self.completions.get(&complete.import_id) {
            return if previous == &complete {
                Ok(false)
            } else {
                Err("conflicting import completion".into())
            };
        }
        self.validate_complete(&complete)?;
        if complete.format_version != 2 {
            return Err("new import completions require the current clock contract".into());
        }
        let bytes = encode(COMPLETE_MAGIC, &complete)?;
        container.append(&bytes).map_err(|e| e.to_string())?;
        container.sync().map_err(|e| e.to_string())?;
        self.ingest_complete(complete)?;
        Ok(true)
    }

    pub fn check_complete(&self, complete: &ImportComplete) -> Result<bool, String> {
        if let Some(previous) = self.completions.get(&complete.import_id) {
            return if previous == complete {
                Ok(false)
            } else {
                Err("conflicting import completion".into())
            };
        }
        self.validate_complete(complete)?;
        Ok(true)
    }
    pub fn open_epoch(&self) -> Option<&ImportStart> {
        self.open.as_ref().and_then(|id| self.starts.get(id))
    }
    pub fn status(&self, id: &str) -> Option<ImportEpochStatus> {
        let start = self.starts.get(id)?.clone();
        Some(match self.completions.get(id) {
            Some(complete) => ImportEpochStatus::Completed {
                start,
                complete: complete.clone(),
            },
            None => ImportEpochStatus::Open(start),
        })
    }
    pub fn statuses(&self) -> Vec<ImportEpochStatus> {
        self.starts
            .keys()
            .filter_map(|id| self.status(id))
            .collect()
    }
    pub fn validate_receipts(&self, receipts: &BTreeMap<String, String>) -> Result<(), String> {
        for (id, complete) in &self.completions {
            let start = &self.starts[id];
            let digest = receipts
                .get(&start.import_key)
                .ok_or("completed import lacks receipt")?;
            if *digest != complete.receipt_digest {
                return Err("import receipt digest mismatch".into());
            }
        }
        Ok(())
    }
    pub fn validate_owner(&self, owner: [u8; 16]) -> Result<(), String> {
        if self.owner == Some(owner) {
            Ok(())
        } else {
            Err("import epoch owner mismatch".into())
        }
    }

    fn check_owner(&self, c: &Container) -> Result<(), String> {
        if self.owner == Some(c.owner_id()) {
            Ok(())
        } else {
            Err("import epoch owner mismatch".into())
        }
    }
    fn ingest_start(&mut self, start: ImportStart) -> Result<(), String> {
        self.validate_start(&start)?;
        if self.starts.contains_key(&start.import_id) {
            return Err("duplicate import start".into());
        }
        if self.open.is_some() {
            return Err("overlapping import epochs".into());
        }
        self.open = Some(start.import_id.clone());
        self.starts.insert(start.import_id.clone(), start);
        Ok(())
    }
    fn ingest_settlement(&mut self, settlement: ImportFreshnessSettlement) -> Result<(), String> {
        self.validate_settlement(&settlement)?;
        if self
            .settlements
            .insert(settlement.import_id.clone(), settlement)
            .is_some()
        {
            return Err("duplicate import Freshness settlement".into());
        }
        Ok(())
    }

    fn validate_settlement(&self, value: &ImportFreshnessSettlement) -> Result<(), String> {
        let start = self
            .starts
            .get(&value.import_id)
            .ok_or("settlement without import start")?;
        if self.open.as_deref() != Some(value.import_id.as_str())
            || start.owner_uuid != value.owner_uuid
            || self
                .processing_binding(&value.import_id)
                .is_some_and(|plan| plan.profile.is_none())
            || ![
                &value.start_digest,
                &value.receipt_digest,
                &value.prefix_digest,
                &value.freshness_state_digest,
            ]
            .iter()
            .all(|s| valid_digest(s))
            || value
                .replay_source_authority
                .as_ref()
                .is_some_and(|authority| !valid_digest(&authority.state_digest))
            || value.start_digest
                != format!(
                    "{:x}",
                    Sha256::digest(serde_json::to_vec(start).map_err(|e| e.to_string())?)
                )
            || value.global_version < start.pre.global_version
            || value.memory_version < start.pre.memory_version
            || value.graph_version < start.pre.graph_version
        {
            return Err("invalid epoch-scoped import Freshness settlement".into());
        }
        Ok(())
    }

    fn ingest_complete(&mut self, complete: ImportComplete) -> Result<(), String> {
        self.validate_complete(&complete)?;
        self.completions
            .insert(complete.import_id.clone(), complete.clone());
        self.open = None;
        Ok(())
    }
    fn validate_start(&self, start: &ImportStart) -> Result<(), String> {
        if !matches!(start.format_version, 1 | 2) {
            return Err("unsupported import epoch clock contract".into());
        }
        if self.owner.is_some_and(|owner| owner != start.owner_uuid) {
            return Err("import epoch owner mismatch".into());
        }
        if start.import_id != import_id(start.owner_uuid, &start.import_key) {
            return Err("invalid deterministic import ID".into());
        }
        if !canonical_import_key(&start.import_key)
            || !valid_source_text(&start.source_namespace)
            || !valid_source_text(&start.source_format)
        {
            return Err("incomplete import start identity".into());
        }
        Ok(())
    }
    fn validate_complete(&self, c: &ImportComplete) -> Result<(), String> {
        let start = self
            .starts
            .get(&c.import_id)
            .ok_or("completion without start")?;
        if self.open.as_deref() != Some(c.import_id.as_str()) || start.owner_uuid != c.owner_uuid {
            return Err("invalid import completion ordering".into());
        }
        if c.format_version != start.format_version {
            return Err("import completion clock contract mismatch".into());
        }
        if c.start_digest
            != format!(
                "{:x}",
                Sha256::digest(serde_json::to_vec(start).map_err(|e| e.to_string())?)
            )
        {
            return Err("import start digest mismatch".into());
        }
        let settlement = self
            .settlements
            .get(&c.import_id)
            .ok_or("import completion lacks preceding Freshness settlement")?;
        if c.receipt_digest != settlement.receipt_digest
            || c.historical_freshness_settlement_digest != settlement.digest()?
            || c.post.global_version < settlement.global_version
            || c.post.memory_version < settlement.memory_version
            || c.post.graph_version < settlement.graph_version
        {
            return Err("import completion Freshness settlement evidence mismatch".into());
        }
        if !watermarks_monotone(start.pre, c.post) || c.completed_at_ns < start.started_at_ns {
            return Err("import completion cut is not monotone".into());
        }
        Ok(())
    }
}

pub fn import_id(owner: [u8; 16], key: &str) -> String {
    format!(
        "{:x}",
        Sha256::digest([owner.as_slice(), key.as_bytes()].concat())
    )
}
fn canonical_import_key(v: &str) -> bool {
    v.len() == 64
        && v.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}
fn valid_source_text(v: &str) -> bool {
    !v.is_empty() && v.len() <= 4096 && !v.contains('\0')
}
fn watermarks_monotone(a: ImportWatermarks, b: ImportWatermarks) -> bool {
    b.global_version >= a.global_version
        && optional_watermark_monotone(a.archive_version, b.archive_version)
        && b.memory_version >= a.memory_version
        && optional_watermark_monotone(a.entity_version, b.entity_version)
        && optional_watermark_monotone(a.relationship_version, b.relationship_version)
        && b.graph_version >= a.graph_version
        && optional_watermark_monotone(a.memory_graph_version, b.memory_graph_version)
        && optional_watermark_monotone(a.vector_version, b.vector_version)
}
fn optional_watermark_monotone(a: Option<u64>, b: Option<u64>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => b >= a,
        (None, None) => true,
        _ => false,
    }
}
pub(crate) fn moved_epoch(bytes: &[u8]) -> Result<(String, [u8; 32]), String> {
    decode(bytes, MOVE_MAGIC)
}
fn encode<T: serde::Serialize>(magic: &[u8; 8], value: &T) -> Result<Vec<u8>, String> {
    let body = serde_json::to_vec(value).map_err(|e| e.to_string())?;
    let len = u32::try_from(body.len()).map_err(|_| "import epoch record too large")?;
    let mut bytes = Vec::with_capacity(12 + body.len());
    bytes.extend_from_slice(magic);
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend_from_slice(&body);
    Ok(bytes)
}
fn decode<T: for<'de> serde::Deserialize<'de>>(bytes: &[u8], magic: &[u8; 8]) -> Result<T, String> {
    if bytes.get(..8) != Some(magic.as_slice()) {
        return Err("invalid import epoch marker".into());
    }
    let raw = bytes.get(8..12).ok_or("truncated import epoch length")?;
    let len = u32::from_le_bytes(raw.try_into().unwrap()) as usize;
    let body = bytes
        .get(12..)
        .filter(|b| b.len() == len)
        .ok_or("invalid import epoch length")?;
    serde_json::from_slice(body).map_err(|e| e.to_string())
}
