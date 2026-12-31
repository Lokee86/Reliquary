//! Durable foreground-round admission. Source identity never changes when a
//! first-pass exception is deferred to later work.
use super::{ImportEpochStore, decode, encode};
use reliquary_container::Container;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub(crate) const MAGIC: &[u8; 8] = b"RELIFGR1";
const MAX_MARKER_BYTES: usize = 32 * 1024 * 1024;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ImportForegroundRound {
    pub import_id: String,
    pub receipt_digest: [u8; 32],
    pub started_at_ns: i64,
    /// A stable first scheduled pass, not a retry-until-empty list.
    pub eligible: Vec<([u8; 32], u32)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ImportForegroundException {
    pub episode_id: [u8; 32],
    pub state: reliquary_insomnia_store::InsomniaWorkState,
    pub attempt_count: u32,
    pub retry_after_ns: Option<i64>,
    pub saved_checkpoint: bool,
    /// A content-free digest ties the original durable reason to this receipt.
    pub reason_digest: Option<[u8; 32]>,
    pub diagnostic_code: Option<String>,
    pub provider_status: Option<u16>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct ImportForegroundNativeReceipt {
    pub import_id: String,
    pub receipt_digest: [u8; 32],
    pub rel_turn: u64,
    pub memory_version: u64,
    pub graph_version: u64,
    /// Entity extraction, vector mappings, Dream and Entity resolution.
    pub completed: [usize; 4],
    pub insomnia_completed: usize,
    pub rel_memories: usize,
    pub phy_memories: usize,
    pub rejected: u64,
    pub exceptions: Vec<ImportForegroundException>,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
pub(super) struct ForegroundState {
    pub(super) round: Option<ImportForegroundRound>,
    pub(super) admitted: bool,
    pub(super) native_ready: Option<ImportForegroundNativeReceipt>,
    pub(super) finished: bool,
    pub(super) suspended: bool,
    pub(super) covered_completed: usize,
    pub(super) background_ready: Option<ImportForegroundNativeReceipt>,
    pub(super) last_background: Option<ImportForegroundNativeReceipt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "phase", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Marker {
    Begin {
        owner: [u8; 16],
        round: ImportForegroundRound,
    },
    Admit {
        owner: [u8; 16],
        import_id: String,
    },
    Ready {
        owner: [u8; 16],
        receipt: ImportForegroundNativeReceipt,
    },
    Finish {
        owner: [u8; 16],
        import_id: String,
    },
    Resume {
        owner: [u8; 16],
        import_id: String,
        memory_version: u64,
        graph_version: u64,
        vector_version: Option<u64>,
    },
    BackgroundReady {
        owner: [u8; 16],
        receipt: ImportForegroundNativeReceipt,
    },
    ReconcileManaged {
        owner: [u8; 16],
        receipt: ImportForegroundNativeReceipt,
    },
    Yield {
        owner: [u8; 16],
        import_id: String,
        managed_complete: bool,
    },
}
impl Marker {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Begin { round, .. } => &round.import_id,
            Self::Ready { receipt, .. }
            | Self::BackgroundReady { receipt, .. }
            | Self::ReconcileManaged { receipt, .. } => &receipt.import_id,
            Self::Admit { import_id, .. }
            | Self::Finish { import_id, .. }
            | Self::Resume { import_id, .. }
            | Self::Yield { import_id, .. } => import_id,
        }
    }
    fn owner(&self) -> [u8; 16] {
        match self {
            Self::Begin { owner, .. }
            | Self::Admit { owner, .. }
            | Self::Ready { owner, .. }
            | Self::Finish { owner, .. }
            | Self::Resume { owner, .. }
            | Self::Yield { owner, .. }
            | Self::BackgroundReady { owner, .. }
            | Self::ReconcileManaged { owner, .. } => *owner,
        }
    }
}
pub(crate) fn marker(payload: &[u8]) -> Result<Marker, String> {
    if payload.len() > MAX_MARKER_BYTES {
        return Err("import foreground marker exceeds bound".into());
    }
    decode(payload, MAGIC)
}
impl ImportEpochStore {
    pub(crate) fn foreground_round(&self, id: &str) -> Option<&ImportForegroundRound> {
        self.foreground.get(id)?.round.as_ref()
    }
    pub(crate) fn foreground_admitted(&self, id: &str) -> bool {
        self.foreground.get(id).is_some_and(|s| s.admitted)
    }
    pub(crate) fn foreground_native_receipt(
        &self,
        id: &str,
    ) -> Option<&ImportForegroundNativeReceipt> {
        self.foreground.get(id)?.native_ready.as_ref()
    }
    pub(crate) fn foreground_finished(&self, id: &str) -> bool {
        self.foreground.get(id).is_some_and(|s| s.finished)
    }
    pub(crate) fn foreground_suspended(&self, id: &str) -> bool {
        self.foreground.get(id).is_some_and(|s| s.suspended)
    }
    pub(crate) fn has_background_imports(&self) -> bool {
        self.foreground.values().any(|s| s.suspended)
    }
    pub(crate) fn foreground_background_covered(&self, id: &str) -> usize {
        self.foreground.get(id).map_or(0, |s| s.covered_completed)
    }
    pub(crate) fn foreground_background_ready(
        &self,
        id: &str,
    ) -> Option<&ImportForegroundNativeReceipt> {
        self.foreground.get(id)?.background_ready.as_ref()
    }
    pub(crate) fn foreground_background_receipt(
        &self,
        id: &str,
    ) -> Option<&ImportForegroundNativeReceipt> {
        let s = self.foreground.get(id)?;
        s.background_ready.as_ref().or(s.last_background.as_ref())
    }
    fn validate_foreground(&self, record: &Marker) -> Result<(), String> {
        let id = record.id();
        let prior = self.foreground.get(id);
        if self.owner != Some(record.owner())
            || self.settlement(id).is_some()
            || self.processing_binding(id).is_none()
        {
            return Err("foreground work requires an owner-bound unsettled import".into());
        }
        if let Marker::Resume {
            memory_version,
            graph_version,
            vector_version,
            ..
        } = record
        {
            let start = self.starts.get(id).ok_or("unknown background import")?;
            if self.open.is_none()
                && !self.has_parked()
                && prior.is_some_and(|p| p.finished && p.suspended)
                && *memory_version >= start.pre.memory_version
                && *graph_version >= start.pre.graph_version
                && super::optional_watermark_monotone(start.pre.vector_version, *vector_version)
            {
                return Ok(());
            }
            return Err(
                "background resume requires an idle owner and exact suspended epoch".into(),
            );
        }
        if !self
            .open_epoch()
            .is_some_and(|s| s.format_version == 2 && s.import_id == id)
        {
            return Err("foreground mutation requires its active native import".into());
        }
        match record {
            Marker::Begin { round, .. }
                if prior.is_none()
                    && round.started_at_ns >= 0
                    && round
                        .eligible
                        .iter()
                        .map(|(id, _)| id)
                        .collect::<BTreeSet<_>>()
                        .len()
                        == round.eligible.len() =>
            {
                Ok(())
            }
            Marker::Admit { .. } if prior.is_some_and(|p| p.round.is_some() && !p.admitted) => {
                Ok(())
            }
            Marker::Ready { receipt, .. }
                if prior.is_some_and(|p| {
                    p.admitted
                        && p.native_ready.is_none()
                        && p.round
                            .as_ref()
                            .is_some_and(|r| r.receipt_digest == receipt.receipt_digest)
                }) =>
            {
                Ok(())
            }
            Marker::Finish { .. }
                if prior.is_some_and(|p| p.native_ready.is_some() && !p.finished) =>
            {
                Ok(())
            }
            Marker::BackgroundReady { receipt, .. }
                if prior.is_some_and(|p| {
                    p.finished
                        && !p.suspended
                        && p.background_ready.is_none()
                        && receipt.insomnia_completed > p.covered_completed
                        && p.round
                            .as_ref()
                            .is_some_and(|r| r.receipt_digest == receipt.receipt_digest)
                }) =>
            {
                Ok(())
            }
            Marker::ReconcileManaged { receipt, .. }
                if prior.is_some_and(|p| {
                    p.finished
                        && !p.suspended
                        && p.round
                            .as_ref()
                            .is_some_and(|r| r.receipt_digest == receipt.receipt_digest)
                        && p.background_ready
                            .as_ref()
                            .or(p.last_background.as_ref())
                            .or(p.native_ready.as_ref())
                            .is_some_and(|old| {
                                old.insomnia_completed == receipt.insomnia_completed
                                    && old.completed == receipt.completed
                            })
                }) =>
            {
                Ok(())
            }
            Marker::Yield {
                managed_complete, ..
            } if prior.is_some_and(|p| {
                p.finished && !p.suspended && (!*managed_complete || p.background_ready.is_some())
            }) =>
            {
                Ok(())
            }
            _ => Err("invalid native import foreground transition".into()),
        }
    }
    fn apply_foreground(&mut self, record: Marker) {
        let id = record.id().to_owned();
        let state = self.foreground.entry(id.clone()).or_default();
        match record {
            Marker::Begin { round, .. } => state.round = Some(round),
            Marker::Admit { .. } => state.admitted = true,
            Marker::Ready { receipt, .. } => state.native_ready = Some(receipt),
            Marker::Finish { .. } => {
                state.finished = true;
                state.suspended = true;
                state.covered_completed = state
                    .native_ready
                    .as_ref()
                    .expect("ready validated")
                    .insomnia_completed;
                self.open = None;
            }
            Marker::Resume {
                memory_version,
                graph_version,
                vector_version,
                ..
            } => {
                let start = self.starts.get_mut(&id).expect("checked");
                start.pre.memory_version = memory_version;
                start.pre.graph_version = graph_version;
                start.pre.vector_version = vector_version;
                state.suspended = false;
                self.open = Some(id);
            }
            Marker::BackgroundReady { receipt, .. } | Marker::ReconcileManaged { receipt, .. } => {
                state.background_ready = Some(receipt)
            }
            Marker::Yield {
                managed_complete, ..
            } => {
                if managed_complete {
                    let receipt = state.background_ready.take().expect("checked");
                    state.covered_completed = receipt.insomnia_completed;
                    state.last_background = Some(receipt);
                }
                state.suspended = true;
                self.open = None;
            }
        }
    }
    pub(crate) fn check_foreground_marker(&self, record: &Marker) -> Result<(), String> {
        self.validate_foreground(record)
    }
    pub(crate) fn append_foreground(
        &mut self,
        container: &mut Container,
        record: Marker,
    ) -> Result<(), String> {
        self.check_owner(container)?;
        self.validate_foreground(&record)?;
        let bytes = encode(MAGIC, &record)?;
        if bytes.len() > MAX_MARKER_BYTES {
            return Err("import foreground marker exceeds bound".into());
        }
        container.append(&bytes).map_err(|e| e.to_string())?;
        container.sync().map_err(|e| e.to_string())?;
        self.apply_foreground(record);
        Ok(())
    }
    pub(super) fn ingest_foreground(&mut self, payload: &[u8]) -> Result<(), String> {
        let record = marker(payload)?;
        self.validate_foreground(&record)?;
        self.apply_foreground(record);
        Ok(())
    }
}
