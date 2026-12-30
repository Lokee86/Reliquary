//! Offline adoption of explicitly mapped, existing Mem0 Memories.
//! No transcript, source episode, embedding or semantic inference is created.
use crate::{ManagementError, user_mutation_id};
use reliquary_owner_session::{
    ManagementRead, PhyWriter, RelWriter,
    model::{MemoryDraft, MemoryError, MemorySourceRef, memory_body_id, memory_id},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_MEM0_EXPORT_BYTES: usize = 32 * 1024 * 1024;
const MAX_RECORDS: usize = 10_000;
const MAX_PROVENANCE_BYTES: usize = 4096;
const MAX_BODY_BYTES: usize = 128 * 1024;
const MIGRATION_TAG: &str = ":migration:mem0:v1:";

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Mapping {
    source_namespace: String,
    #[serde(default)]
    private_user_id: Option<String>,
    #[serde(default)]
    project_memory_ids: BTreeSet<String>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationDestination {
    Rel,
    Phy,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum MigrationStatus {
    Ready,
    Imported,
    Duplicate,
    DuplicateSource,
    Unmapped,
    Unsupported,
    Conflict,
}

#[derive(Clone, Debug, Serialize)]
pub struct MigrationRecordReport {
    pub index: usize,
    pub source_id: Option<String>,
    pub destination: Option<MigrationDestination>,
    pub destination_owner: Option<String>,
    pub memory_id: Option<String>,
    pub status: MigrationStatus,
    pub reason: Option<&'static str>,
    pub unmapped_fields: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct MigrationDestinationCounts {
    pub ready: usize,
    pub imported: usize,
    pub duplicates: usize,
    pub conflicts: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Mem0MigrationReport {
    pub format: &'static str,
    pub source_sha256: String,
    pub mapping_sha256: String,
    pub source_namespace: String,
    pub records: Vec<MigrationRecordReport>,
    pub source_count: usize,
    pub ready: usize,
    pub imported: usize,
    pub duplicates: usize,
    pub duplicate_source: usize,
    pub unmapped: usize,
    pub unsupported: usize,
    pub conflicts: usize,
    pub rel: MigrationDestinationCounts,
    pub phy: MigrationDestinationCounts,
    /// All non-null vectors are deliberately excluded, irrespective of dimensions.
    pub omitted_vectors: usize,
    pub envelope_unmapped_fields: Vec<String>,
}

struct Candidate {
    index: usize,
    destination: MigrationDestination,
    source_id: String,
    origin_json: String,
    content: String,
    category: String,
    created_at_ns: i64,
    updated_at_ns: i64,
}

pub struct Mem0MigrationPlan {
    report: Mem0MigrationReport,
    candidates: Vec<Candidate>,
}

fn invalid(reason: &'static str) -> ManagementError {
    ManagementError::InvalidInput(reason)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

fn hash(bytes: &[u8]) -> String {
    hex(&Sha256::digest(bytes))
}

fn valid_id(value: &str) -> bool {
    !value.trim().is_empty() && value.len() <= 256 && !value.chars().any(char::is_control)
}

fn optional_id(row: &Map<String, Value>, key: &str) -> Result<Option<String>, &'static str> {
    match row.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(value)) if valid_id(value) => Ok(Some(value.clone())),
        _ => Err("invalid source scope identifier"),
    }
}

fn timestamp(row: &Map<String, Value>, field: &str) -> Option<i64> {
    chrono::DateTime::parse_from_rfc3339(row.get(field)?.as_str()?)
        .ok()?
        .timestamp_nanos_opt()
        .filter(|time| *time >= 0)
}

/// The adapter accepts the documented get_all results envelope or its results array.
/// It rejects conflicting repetitions before opening any owner writer.
pub fn prepare_mem0_migration(
    source_bytes: &[u8],
    mapping_bytes: &[u8],
    has_phy: bool,
) -> Result<Mem0MigrationPlan, ManagementError> {
    if source_bytes.len() > MAX_MEM0_EXPORT_BYTES || mapping_bytes.len() > MAX_MEM0_EXPORT_BYTES {
        return Err(invalid("Mem0 migration input exceeds byte bound"));
    }
    let mapping: Mapping =
        serde_json::from_slice(mapping_bytes).map_err(|_| invalid("invalid Mem0 mapping JSON"))?;
    if !valid_id(&mapping.source_namespace)
        || mapping
            .private_user_id
            .as_deref()
            .is_some_and(|id| !valid_id(id))
        || mapping.project_memory_ids.iter().any(|id| !valid_id(id))
    {
        return Err(invalid("invalid Mem0 mapping identity"));
    }
    let mut source: Value =
        serde_json::from_slice(source_bytes).map_err(|_| invalid("invalid Mem0 export JSON"))?;
    source.sort_all_objects();
    let (rows, envelope_unmapped_fields) = match &source {
        Value::Array(rows) => (rows, Vec::new()),
        Value::Object(envelope) => (
            envelope
                .get("results")
                .and_then(Value::as_array)
                .ok_or_else(|| invalid("Mem0 export requires results array"))?,
            envelope
                .keys()
                .filter(|key| key.as_str() != "results")
                .cloned()
                .collect(),
        ),
        _ => return Err(invalid("Mem0 export requires an array")),
    };
    if rows.len() > MAX_RECORDS {
        return Err(invalid(
            "Mem0 migration record bound exceeded; split export into pages",
        ));
    }
    let mut plan = Mem0MigrationPlan {
        report: Mem0MigrationReport {
            format: "mem0_get_all_v1",
            source_sha256: hash(source_bytes),
            mapping_sha256: hash(mapping_bytes),
            source_namespace: mapping.source_namespace.clone(),
            records: Vec::with_capacity(rows.len()),
            source_count: rows.len(),
            ready: 0,
            imported: 0,
            duplicates: 0,
            duplicate_source: 0,
            unmapped: 0,
            unsupported: 0,
            conflicts: 0,
            rel: MigrationDestinationCounts::default(),
            phy: MigrationDestinationCounts::default(),
            omitted_vectors: 0,
            envelope_unmapped_fields,
        },
        candidates: Vec::new(),
    };
    let mut seen = BTreeMap::<String, &Value>::new();
    for (index, value) in rows.iter().enumerate() {
        let id = value
            .get("id")
            .and_then(Value::as_str)
            .filter(|s| valid_id(s))
            .map(str::to_owned);
        let mut report = MigrationRecordReport {
            index,
            source_id: id.clone(),
            destination: None,
            destination_owner: None,
            memory_id: None,
            status: MigrationStatus::Unsupported,
            reason: None,
            unmapped_fields: Vec::new(),
        };
        if let Some(row) = value.as_object() {
            report.unmapped_fields = row
                .keys()
                .filter(|key| {
                    !matches!(
                        key.as_str(),
                        "id" | "memory"
                            | "user_id"
                            | "agent_id"
                            | "app_id"
                            | "run_id"
                            | "session_id"
                            | "actor_id"
                            | "role"
                            | "attributed_to"
                            | "linked_memory_ids"
                            | "created_at"
                            | "updated_at"
                            | "metadata"
                            | "categories"
                            | "source"
                            | "source_id"
                            | "source_message_ids"
                            | "expiration_date"
                    )
                })
                .cloned()
                .collect();
            if ["embedding", "vector", "vectors", "embeddings"]
                .iter()
                .any(|key| row.get(*key).is_some_and(|v| !v.is_null()))
            {
                plan.report.omitted_vectors += 1;
            }
        }
        if let Some(ref id) = id {
            if let Some(previous) = seen.get(id) {
                if *previous != value {
                    return Err(invalid("conflicting Mem0 source ID repetitions"));
                }
                report.status = MigrationStatus::DuplicateSource;
                report.reason = Some("identical source row already considered");
                plan.report.records.push(report);
                continue;
            }
            seen.insert(id.clone(), value);
        }
        match candidate(index, value, &mapping, has_phy) {
            Ok(candidate) => {
                report.destination = Some(candidate.destination);
                report.status = MigrationStatus::Ready;
                plan.candidates.push(candidate);
            }
            Err((status, reason)) => {
                report.status = status;
                report.reason = Some(reason);
            }
        }
        plan.report.records.push(report);
    }
    Ok(plan)
}

type Rejected = (MigrationStatus, &'static str);
fn unsupported(reason: &'static str) -> Rejected {
    (MigrationStatus::Unsupported, reason)
}
fn unmapped(reason: &'static str) -> Rejected {
    (MigrationStatus::Unmapped, reason)
}

fn candidate(
    index: usize,
    value: &Value,
    mapping: &Mapping,
    has_phy: bool,
) -> Result<Candidate, Rejected> {
    let row = value
        .as_object()
        .ok_or_else(|| unsupported("record is not an object"))?;
    let id = optional_id(row, "id")
        .map_err(unsupported)?
        .ok_or_else(|| unsupported("missing Mem0 ID"))?;
    let user = optional_id(row, "user_id").map_err(unsupported)?;
    for key in ["agent_id", "app_id", "run_id", "session_id", "actor_id"] {
        optional_id(row, key).map_err(unsupported)?;
    }
    // User-bound records can NEVER enter a shared REL, even if explicitly
    // listed there. An unbound record needs a positive per-ID project mapping.
    // Reject unexpected alternate user fields rather than ignore possible scope.
    let metadata = row.get("metadata").and_then(Value::as_object);
    if row
        .get("metadata")
        .is_some_and(|v| !v.is_null() && !v.is_object())
    {
        return Err(unsupported("metadata must be an object or null"));
    }
    let alternate_user = |fields: &Map<String, Value>| {
        ["userId", "user", "principal", "principal_id"]
            .iter()
            .any(|key| fields.get(*key).is_some_and(|v| !v.is_null()))
    };
    if alternate_user(row) || metadata.is_some_and(alternate_user) {
        return Err(unmapped("unrecognized user scope field"));
    }
    let metadata_user = metadata
        .and_then(|m| m.get("user_id"))
        .filter(|v| !v.is_null());
    let private_or_unclear = |fields: &Map<String, Value>| {
        ["scope", "visibility"].iter().any(|key| {
            fields.get(*key).is_some_and(|value| {
                !value.is_null()
                    && !value.as_str().is_some_and(|s| {
                        matches!(
                            s.to_ascii_lowercase().as_str(),
                            "project" | "public" | "shared"
                        )
                    })
            })
        }) || fields
            .get("private")
            .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false))
    };
    // Mem0 v3 promotes actor/role/attributed_to in OSS results.
    // A user-attributed or ambiguously attributed result cannot be sent
    // to the shared owner simply because the user_id was omitted.
    let user_attribution = |fields: &Map<String, Value>| {
        ["role", "attributed_to"].iter().any(|key| {
            fields
                .get(*key)
                .is_some_and(|v| !v.is_null() && v.as_str() != Some("assistant"))
        }) || (fields.get("actor_id").is_some_and(|v| !v.is_null())
            && fields.get("role").and_then(Value::as_str) != Some("assistant")
            && fields.get("attributed_to").and_then(Value::as_str) != Some("assistant"))
    };
    let private_marked = private_or_unclear(row)
        || metadata.is_some_and(private_or_unclear)
        || user_attribution(row)
        || metadata.is_some_and(user_attribution);

    let destination = if let Some(user) = user {
        if mapping.private_user_id.as_deref() != Some(user.as_str()) || !has_phy {
            return Err(unmapped(
                "user-bound record requires the matching private PHY",
            ));
        }
        if metadata_user.is_some_and(|v| v.as_str() != Some(user.as_str())) {
            return Err(unmapped("conflicting metadata user identity"));
        }
        MigrationDestination::Phy
    } else {
        if private_marked || metadata_user.is_some() {
            return Err(unmapped(
                "private or user-marked record has no mapped user_id",
            ));
        }
        if !mapping.project_memory_ids.contains(&id) {
            return Err(unmapped("record has no explicit project mapping"));
        }
        MigrationDestination::Rel
    };

    let content = row
        .get("memory")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty() && s.len() <= MAX_BODY_BYTES)
        .ok_or_else(|| unsupported("missing, empty, or oversized Memory text"))?;
    if ["expiration_date", "expirationDate"].iter().any(|key| {
        row.get(*key).is_some_and(|v| !v.is_null())
            || metadata
                .and_then(|m| m.get(*key))
                .is_some_and(|v| !v.is_null())
    }) {
        return Err(unsupported("expiration policy cannot be safely migrated"));
    }
    if row.get("lifecycle_state").is_some_and(|v| {
        !v.is_null()
            && !v
                .as_str()
                .is_some_and(|s| matches!(s, "active" | "current"))
    }) || ["is_deleted", "deleted", "archived"].iter().any(|key| {
        row.get(*key)
            .is_some_and(|v| !v.is_null() && v.as_bool() != Some(false))
    }) {
        return Err(unsupported(
            "source lifecycle state cannot be safely adopted",
        ));
    }
    let created_at_ns = timestamp(row, "created_at")
        .ok_or_else(|| unsupported("missing or invalid source created_at"))?;
    let updated_at_ns = if row.get("updated_at").is_none_or(Value::is_null) {
        created_at_ns
    } else {
        timestamp(row, "updated_at")
            .filter(|t| *t >= created_at_ns)
            .ok_or_else(|| unsupported("invalid source updated_at"))?
    };
    let category = row
        .get("categories")
        .and_then(Value::as_array)
        .and_then(|v| v.first())
        .and_then(Value::as_str)
        .filter(|s| valid_id(s))
        .unwrap_or("imported")
        .to_owned();
    // The archived source node is a clearly labeled *adoption* reference,
    // not a fictitious Archive turn. Keep the original identifiers and available
    // provenance together, with a small bound consistent with inspection.
    let mut origin = Map::new();
    origin.insert(
        "namespace".into(),
        Value::String(mapping.source_namespace.clone()),
    );
    for key in [
        "id",
        "user_id",
        "agent_id",
        "app_id",
        "run_id",
        "session_id",
        "actor_id",
        "role",
        "attributed_to",
        "linked_memory_ids",
        "created_at",
        "updated_at",
        "metadata",
        "categories",
        "source",
        "source_id",
        "source_message_ids",
    ] {
        if let Some(value) = row.get(key) {
            origin.insert(key.into(), value.clone());
        }
    }
    let mut origin = Value::Object(origin);
    origin.sort_all_objects();
    let origin_json =
        serde_json::to_string(&origin).map_err(|_| unsupported("invalid provenance"))?;
    if origin_json.len() + 256 > MAX_PROVENANCE_BYTES {
        return Err(unsupported("source provenance exceeds inspection bound"));
    }
    Ok(Candidate {
        index,
        destination,
        source_id: id,
        origin_json,
        content: content.to_owned(),
        category,
        created_at_ns,
        updated_at_ns,
    })
}

impl Candidate {
    fn draft(
        &self,
        owner: [u8; 16],
        principal: &str,
        namespace: &str,
    ) -> Result<MemoryDraft, ManagementError> {
        let source_key = serde_json::to_vec(&(namespace, &self.source_id))
            .map_err(|_| invalid("source identity"))?;
        let mutation_id = user_mutation_id(principal, "mem0-migration-v1", &hash(&source_key))?;
        let source_node_id = format!(
            "management:{mutation_id}{MIGRATION_TAG}{}",
            self.origin_json
        );
        Ok(MemoryDraft {
            title: "Imported Mem0 memory".into(),
            content: self.content.clone(),
            category: self.category.clone(),
            memory_type: "fact".into(),
            authority_kind: "direct".into(),
            temporal_status: "current".into(),
            scope: match self.destination {
                MigrationDestination::Rel => "project",
                MigrationDestination::Phy => "user",
            }
            .into(),
            lifecycle_state: "knowledge".into(),
            archived: false,
            parent_id: None,
            superseded_by: None,
            source_node_id: Some(source_node_id.clone()),
            content_source_conversation_id: None,
            content_source_node_id: None,
            grounding_source_conversation_id: None,
            grounding_source_node_id: None,
            source_episode_id: None,
            source_ref: Some(MemorySourceRef {
                owner_id: hex(&owner),
                principal_id: Some(principal.to_owned()),
                source_episode_id: [0; 32],
                source_node_id,
                content_source_conversation_id: None,
                content_source_node_id: None,
                grounding_source_conversation_id: None,
                grounding_source_node_id: None,
            }),
            // The export's creation date describes the imported fact record,
            // not the date of a nonexistent originating message.
            source_time_ns: None,
            temporal_inference: None,
            mutation_id,
            created_at_ns: self.created_at_ns,
            updated_at_ns: self.updated_at_ns,
        })
    }
}

fn status(
    read: &ManagementRead<'_>,
    draft: &MemoryDraft,
) -> Result<MigrationStatus, ManagementError> {
    let id = memory_id(&draft.mutation_id);
    match read.memory_record(id, Some(1)) {
        Ok(record) => {
            let same = record.revision == 1
                && record.mutation_id == draft.mutation_id
                && record.body_id == memory_body_id(&draft.title, &draft.content)
                && record.source_ref == draft.source_ref
                && record.source_node_id == draft.source_node_id
                && record.created_at_ns == draft.created_at_ns
                && record.updated_at_ns == draft.updated_at_ns
                && record.scope == draft.scope
                && record.category == draft.category
                && record.memory_type == draft.memory_type
                && record.authority_kind == draft.authority_kind
                && record.temporal_status == draft.temporal_status
                && record.lifecycle_state == draft.lifecycle_state
                && record.archived == draft.archived
                && record.source_time_ns == draft.source_time_ns;
            Ok(if same {
                MigrationStatus::Duplicate
            } else {
                MigrationStatus::Conflict
            })
        }
        Err(MemoryError::MissingMemory) => {
            // A tombstone still reserves the identity; do not resurrect it.
            Ok(if read.memory_terminal(id, read.versions().0).is_some() {
                MigrationStatus::Conflict
            } else {
                MigrationStatus::Ready
            })
        }
        Err(MemoryError::TerminalTombstone) => Ok(MigrationStatus::Conflict),
        Err(error) => Err(ManagementError::Owner(error.to_string())),
    }
}

impl Mem0MigrationPlan {
    pub fn preview_owner(
        &mut self,
        read: &ManagementRead<'_>,
        principal: &str,
        destination: MigrationDestination,
    ) -> Result<(), ManagementError> {
        for candidate in self
            .candidates
            .iter()
            .filter(|c| c.destination == destination)
        {
            let draft = candidate.draft(read.owner_id, principal, &self.report.source_namespace)?;
            let report = &mut self.report.records[candidate.index];
            report.destination_owner = Some(hex(&read.owner_id));
            report.memory_id = Some(hex(&memory_id(&draft.mutation_id).0));
            report.status = status(read, &draft)?;
            report.reason = match report.status {
                MigrationStatus::Conflict => {
                    Some("source identity conflicts with destination history")
                }
                MigrationStatus::Duplicate => {
                    Some("source identity and retained first revision match")
                }
                _ => None,
            };
        }
        Ok(())
    }

    pub fn has_conflicts(&self) -> bool {
        self.report
            .records
            .iter()
            .any(|r| r.status == MigrationStatus::Conflict)
    }

    pub fn apply_rel(
        &mut self,
        writer: &mut RelWriter,
        principal: &str,
    ) -> Result<(), ManagementError> {
        self.preview_owner(
            &writer.read_session().management_read(),
            principal,
            MigrationDestination::Rel,
        )?;
        if self.has_conflicts() {
            return Err(ManagementError::Conflict);
        }
        for candidate in self
            .candidates
            .iter()
            .filter(|c| c.destination == MigrationDestination::Rel)
        {
            let report = &mut self.report.records[candidate.index];
            if report.status != MigrationStatus::Ready {
                continue;
            }
            let draft =
                candidate.draft(writer.owner_id(), principal, &self.report.source_namespace)?;
            writer
                .publish_direct_memory(principal, draft)
                .map_err(|error| ManagementError::Owner(error.to_string()))?;
            report.status = MigrationStatus::Imported;
        }
        Ok(())
    }

    pub fn apply_phy(
        &mut self,
        writer: &mut PhyWriter,
        principal: &str,
    ) -> Result<(), ManagementError> {
        let owner = {
            let read = writer
                .management_read()
                .map_err(|error| ManagementError::Owner(error.to_string()))?;
            self.preview_owner(&read, principal, MigrationDestination::Phy)?;
            read.owner_id
        };
        if self.has_conflicts() {
            return Err(ManagementError::Conflict);
        }
        for candidate in self
            .candidates
            .iter()
            .filter(|c| c.destination == MigrationDestination::Phy)
        {
            let report = &mut self.report.records[candidate.index];
            if report.status != MigrationStatus::Ready {
                continue;
            }
            let draft = candidate.draft(owner, principal, &self.report.source_namespace)?;
            writer
                .publish_direct_memory(principal, draft)
                .map_err(|error| ManagementError::Owner(error.to_string()))?;
            report.status = MigrationStatus::Imported;
        }
        Ok(())
    }

    pub fn report(mut self) -> Mem0MigrationReport {
        for row in &self.report.records {
            if let Some(destination) = row.destination {
                let counts = match destination {
                    MigrationDestination::Rel => &mut self.report.rel,
                    MigrationDestination::Phy => &mut self.report.phy,
                };
                match row.status {
                    MigrationStatus::Ready => counts.ready += 1,
                    MigrationStatus::Imported => counts.imported += 1,
                    MigrationStatus::Duplicate => counts.duplicates += 1,
                    MigrationStatus::Conflict => counts.conflicts += 1,
                    _ => {}
                }
            }
            match row.status {
                MigrationStatus::Ready => self.report.ready += 1,
                MigrationStatus::Imported => self.report.imported += 1,
                MigrationStatus::Duplicate => self.report.duplicates += 1,
                MigrationStatus::DuplicateSource => self.report.duplicate_source += 1,
                MigrationStatus::Unmapped => self.report.unmapped += 1,
                MigrationStatus::Unsupported => self.report.unsupported += 1,
                MigrationStatus::Conflict => self.report.conflicts += 1,
            }
        }
        self.report
    }
}
