//! Explicit staged-copy application. An upgraded owner must be selected;
//! native files and unsupported cohorts are refused before publication.
use super::*;
use reliquary_dream::{
    DreamCandidateConfig, DreamClassifier, DreamVerificationPolicy, DreamVerifier,
};
use reliquary_owner_session::records::foreign_memory::{
    ForeignAuditKind, ForeignEntityCoverageRequest,
};
use reliquary_owner_session::{
    PhyWriter, RelWriter,
    model::{CompatibilityProfileId, MemoryBody, MemoryId},
};
use reliquary_switchboard::{DecisionEndpoint, GeneralEndpoint, GeneralEndpointError};
use reliquary_vectors::EmbeddingEndpoint;

pub enum MigrationWriter<'a> {
    Rel(&'a mut RelWriter),
    Phy(&'a mut PhyWriter),
}
impl MigrationWriter<'_> {
    fn read(&self) -> crate::EntityOwnerSession<'_> {
        match self {
            Self::Rel(w) => crate::EntityOwnerSession::Rel(w.read_session()),
            Self::Phy(w) => crate::EntityOwnerSession::MountedPhy(w),
        }
    }
    fn destination(&self) -> MigrationDestination {
        match self {
            Self::Rel(_) => MigrationDestination::Rel,
            Self::Phy(_) => MigrationDestination::Phy,
        }
    }
}
macro_rules! both{($w:expr,$method:ident($($args:expr),*))=>{match $w{MigrationWriter::Rel(w)=>w.$method($($args),*),MigrationWriter::Phy(w)=>w.$method($($args),*)}.map_err(|e|e.to_string())}}
struct Route<'a>(&'a dyn GeneralEndpoint);
impl GeneralEndpoint for Route<'_> {
    fn model(&self) -> &str {
        self.0.model()
    }
    fn complete_json(
        &self,
        prompt: &str,
        input: &str,
        schema: &str,
        shape: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        self.0.complete_json(prompt, input, schema, shape)
    }
}
pub struct ForeignApplyRoutes<'a, E> {
    pub classification: &'a dyn DecisionEndpoint,
    pub entity: &'a dyn GeneralEndpoint,
    pub entity_extraction: &'a dyn GeneralEndpoint,
    pub dream: &'a dyn GeneralEndpoint,
    pub dream_verification: &'a dyn GeneralEndpoint,
    pub audit: &'a dyn GeneralEndpoint,
    pub ego: &'a dyn GeneralEndpoint,
    pub audit_verification: &'a dyn DecisionEndpoint,
    pub embedding: &'a E,
    pub profile: Option<CompatibilityProfileId>,
    pub token_count: &'a (dyn Fn(&str) -> u64 + Sync),
    pub as_of: &'a str,
    pub now_ns: i64,
}
#[derive(Clone, Debug, Serialize)]
pub struct ForeignApplyOutcome {
    pub cohort: [u8; 32],
    pub admitted: usize,
    pub entity_complete: usize,
    pub vectors_ready: usize,
    pub vectors_excluded_archived: usize,
    pub dream_complete: usize,
    pub ordinary_perception_complete: bool,
    pub foreign_ego_complete: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ForeignApplyBatchResult {
    pub cohort: Option<[u8; 32]>,
    pub members: usize,
    pub member_ids: Vec<String>,
    pub source_rows: usize,
    pub new_births: usize,
    pub missing_source: usize,
    pub missing_source_ids: Vec<String>,
    pub complete: Option<ForeignApplyOutcome>,
    pub held: Option<String>,
}

/// Run the supported owner-local migration on a verified staged 2.3 copy. This
/// function never upgrades, replaces or removes original files. Only the
/// caller's authorized owner-specific routes are invoked. Retry reads durable
/// receipts before calling models. Model holds return an error without
/// inventing stage completion, leaving the staged copy intact and resumable.
pub fn apply_foreign_owner<E: EmbeddingEndpoint>(
    plan: &mut Mem0MigrationPlan,
    writer: &mut MigrationWriter<'_>,
    principal: &str,
    routes: &ForeignApplyRoutes<'_, E>,
) -> Result<Vec<ForeignApplyBatchResult>, String> {
    let destination = writer.destination();
    {
        let owner = writer.read();
        let read = owner.management_read().map_err(|e| e.to_string())?;
        if !read.foreign_admission_enabled() {
            return Err("apply requires explicitly upgraded staged owner".into());
        }
        plan.preview_owner(&read, principal, destination)
            .map_err(|e| e.to_string())?;
    }
    if plan.report.records.iter().any(|r| {
        matches!(
            r.status,
            MigrationStatus::Conflict | MigrationStatus::Unsupported | MigrationStatus::Unmapped
        )
    }) {
        return Err("foreign apply has unresolved mapping or conflicts".into());
    }
    let batches = {
        let owner = writer.read();
        let read = owner.management_read().map_err(|e| e.to_string())?;
        plan.prepared_batches(&read, principal, destination)?
    };
    let mut results = Vec::with_capacity(batches.len());
    let mut profile = routes.profile;
    for batch in batches {
        let cid = batch.cohort.as_ref().map(ForeignCohortReceipt::id);
        let members = batch.rows.len() + batch.missing.len();
        let member_ids = batch
            .cohort
            .as_ref()
            .map(|cohort| cohort.member_ids().map(|id| hex(&id.0)).collect::<Vec<_>>())
            .unwrap_or_else(|| {
                batch
                    .rows
                    .iter()
                    .map(|r| hex(&r.receipt.memory_id().0))
                    .collect()
            });
        let source_rows = batch.rows.iter().filter(|r| r.index.is_some()).count();
        let missing_source = batch.missing.len();
        let missing_source_ids = batch.missing.iter().map(|id| hex(&id.0)).collect();
        let mut result = ForeignApplyBatchResult {
            cohort: cid,
            members,
            member_ids,
            source_rows,
            new_births: 0,
            missing_source,
            missing_source_ids,
            complete: None,
            held: None,
        };
        if batch.oversized || missing_source > 0 {
            result.held = Some(if missing_source > 0 {
                "pending prior cohort has source members absent from this export and without retained body".into()
            } else {
                "individual Memory or legacy cohort exceeds supported source audit bound".into()
            });
            results.push(result);
            continue;
        }
        let before = {
            let owner = writer.read();
            let read = owner.management_read().map_err(|e| e.to_string())?;
            cid.and_then(|c| read.foreign_cohort_status(c))
                .map_or(0, |s| s.admitted_births)
        };
        match apply_foreign_batch(plan, writer, principal, routes, batch, &mut profile) {
            Ok(outcome) => result.complete = Some(outcome),
            Err(error) => result.held = Some(error),
        }
        let after = {
            let owner = writer.read();
            let read = owner.management_read().map_err(|e| e.to_string())?;
            cid.and_then(|c| read.foreign_cohort_status(c))
                .map_or(0, |s| s.admitted_births)
        };
        result.new_births = after.saturating_sub(before);
        results.push(result);
    }
    Ok(results)
}

fn apply_foreign_batch<E: EmbeddingEndpoint>(
    plan: &mut Mem0MigrationPlan,
    writer: &mut MigrationWriter<'_>,
    principal: &str,
    routes: &ForeignApplyRoutes<'_, E>,
    batch: PlannedForeignBatch,
    selected_profile: &mut Option<CompatibilityProfileId>,
) -> Result<ForeignApplyOutcome, String> {
    let cohort = batch.cohort.ok_or("missing foreign cohort")?;
    let mut rows = batch.rows;
    let cid = cohort.id();
    // Select only a destination profile compatible with its configured route;
    // do not import source vectors. Existing settled cohorts need no probe.
    let pinned = {
        let owner = writer.read();
        let read = owner.management_read().map_err(|e| e.to_string())?;
        rows.iter()
            .filter_map(|r| {
                read.foreign_dream_begin(r.receipt.memory_id())
                    .map(|b| b.profile)
            })
            .collect::<BTreeSet<_>>()
    };
    if pinned.len() > 1 {
        return Err("foreign cohort has conflicting pinned destination profiles".into());
    }
    let profile = if let Some(profile) = pinned.first().copied().or(*selected_profile) {
        if writer
            .read()
            .active_compatibility_profile(profile)
            .is_none()
        {
            return Err("foreign destination profile is not active".into());
        }
        profile
    } else {
        let infos = match writer {
            MigrationWriter::Rel(w) => w.read_session().memory_vector_infos(),
            MigrationWriter::Phy(w) => w.memory_vector_infos(),
        };
        let existing = infos
            .into_iter()
            .map(|i| i.compatibility_profile_id)
            .collect::<BTreeSet<_>>();
        let mut accepted = None;
        for id in &existing {
            if let Some(p) = writer.read().active_compatibility_profile(*id) {
                if crate::verify_compatibility_profile(&p, routes.embedding).is_ok() {
                    accepted = Some(*id);
                    break;
                }
            }
        }
        if let Some(id) = accepted {
            id
        } else if existing.is_empty() {
            let p = crate::prepare_compatibility_profile(routes.embedding)
                .map_err(|e| e.to_string())?;
            both!(writer, publish_compatibility_profile(p))?
        } else {
            return Err(
                "configured embedding route matches no retained destination vector profile".into(),
            );
        }
    };
    if selected_profile.is_none() {
        *selected_profile = Some(profile);
    }
    let ids = rows
        .iter()
        .map(|r| r.receipt.memory_id())
        .collect::<Vec<_>>();
    both!(writer, begin_foreign_cohort(principal, cohort.clone()))?;
    // Classify immediately before each durable receipt/birth. No discarded
    // all-export speculative model pass and no repeat for retained receipts.
    for row in &mut rows {
        if !row.retained {
            plan.classify_planned_row(
                row,
                writer.read().owner_id(),
                principal,
                routes.classification,
            )?;
            if !cohort.contains(&row.receipt)? {
                return Err("classification changed immutable source membership".into());
            }
        }
        both!(
            writer,
            publish_foreign_memory(principal, cid, row.receipt.clone(), &row.content)
        )?;
    }
    for row in &rows {
        let receipt = &row.receipt;
        let content = &row.content;
        let id = receipt.memory_id();
        let existing = {
            let owner = writer.read();
            let read = owner.management_read().map_err(|e| e.to_string())?;
            read.foreign_entity_coverage(id).cloned()
        };
        let coverage: ForeignEntityCoverageRequest = if let Some(previous) = existing {
            previous
        } else {
            let (_, coverage) = evaluate_foreign_entity_coverage(
                routes.entity_extraction,
                cid,
                receipt,
                MemoryBody {
                    title: String::new(),
                    content: content.clone(),
                },
                routes
                    .entity_extraction
                    .contract_digest("foreign_missing_entity_mentions"),
            )
            .map_err(|e| e.to_string())?;
            both!(
                writer,
                commit_foreign_entity_coverage(principal, coverage.clone())
            )?;
            coverage
        };
        if coverage.cohort != cid || coverage.overlapping_additions != 0 {
            return Err(
                "foreign entity ambiguity or different prior cohort requires adjudication".into(),
            );
        }
        for key in coverage.known.iter().chain(coverage.discovered.iter()) {
            let already = {
                let owner = writer.read();
                let read = owner.management_read().map_err(|e| e.to_string())?;
                read.mention(*key).is_some()
            };
            if already {
                continue;
            }
            let span = [key.start_byte, key.end_byte];
            let source_id = receipt
                .entity_evidence()
                .iter()
                .find(|x| x.span == Some(span))
                .map(|x| x.entity_id.clone());
            let text = content
                .get(span[0] as usize..span[1] as usize)
                .ok_or("invalid admitted Entity span")?
                .to_owned();
            let input = crate::EntityMemoryMention {
                owner_id: writer.read().owner_id(),
                memory_id: id,
                field: reliquary_entity_resolution::TextField::Content,
                start_byte: span[0] as usize,
                end_byte: span[1] as usize,
                text,
            };
            let request = evaluate_foreign_entity_mention(
                writer.read(),
                cid,
                source_id,
                input,
                Route(routes.entity),
                routes.now_ns,
                routes.entity.contract_digest("entity_resolution"),
            )
            .map_err(|e| e.to_string())?;
            both!(writer, commit_foreign_entity_mention(principal, request))?;
        }
    }
    let entity_complete = {
        let owner = writer.read();
        let read = owner.management_read().map_err(|e| e.to_string())?;
        read.foreign_entity_stage_status(cid)
            .map_err(|e| e.to_string())?
            .complete
    };
    if entity_complete != ids.len() {
        return Err("foreign Entity stage remains held".into());
    }
    let missing_ids = {
        let owner = writer.read();
        let read = owner.management_read().map_err(|e| e.to_string())?;
        ids.iter()
            .copied()
            .filter(|id| !read.foreign_dream_settled(*id))
            .collect::<Vec<MemoryId>>()
    };
    for chunk in missing_ids.chunks(reliquary_owner_session::MAX_MEMORY_VECTOR_BATCH_ROWS) {
        let input = both!(writer, foreign_memory_vector_input(cid, profile, chunk))?;
        let computed =
            crate::evaluate_memory_vectors(input, routes.embedding).map_err(|e| e.to_string())?;
        match writer {
            MigrationWriter::Rel(w) => crate::commit_foreign_rel_memory_vectors(w, cid, &computed),
            MigrationWriter::Phy(w) => crate::commit_foreign_phy_memory_vectors(w, cid, &computed),
        }
        .map_err(|e| e.to_string())?;
    }
    let classifier = DreamClassifier::new(Route(routes.dream));
    let verifier = DreamVerifier::new(Route(routes.dream_verification));
    for id in &ids {
        let mut dream_writer = match writer {
            MigrationWriter::Rel(w) => dream::ForeignDreamWriter::Rel(w),
            MigrationWriter::Phy(w) => dream::ForeignDreamWriter::Phy(w),
        };
        if let Some(prepared) = dream::prepare_foreign_dream(
            &mut dream_writer,
            principal,
            cid,
            *id,
            profile,
            DreamCandidateConfig::default(),
        )
        .map_err(|e| e.to_string())?
        {
            let evaluated = prepared
                .evaluate(
                    &classifier,
                    &verifier,
                    DreamVerificationPolicy::default(),
                    routes.now_ns,
                )
                .map_err(|e| e.to_string())?;
            dream::commit_foreign_dream(&mut dream_writer, principal, evaluated)
                .map_err(|e| e.to_string())?;
        }
    }
    for kind in [ForeignAuditKind::Perception, ForeignAuditKind::Ego] {
        if let Some(receipt) = audit::evaluate_foreign_audit(
            writer.read(),
            cid,
            kind,
            if kind == ForeignAuditKind::Ego {
                routes.ego
            } else {
                routes.audit
            },
            routes.audit_verification,
            routes.as_of,
            routes.token_count,
        )? {
            both!(writer, commit_foreign_audit(principal, receipt))?;
        }
    }
    let owner = writer.read();
    let read = owner.management_read().map_err(|e| e.to_string())?;
    let admitted = read
        .foreign_cohort_status(cid)
        .ok_or("missing admitted cohort")?
        .admitted_births;
    let vectors = read
        .foreign_cohort_vector_status(cid, profile)
        .map_err(|e| e.to_string())?;
    let dream_complete = read
        .foreign_dream_stage_status(cid)
        .map_err(|e| e.to_string())?
        .complete;
    let outcome = ForeignApplyOutcome {
        cohort: cid,
        admitted,
        entity_complete,
        vectors_ready: vectors.ready,
        vectors_excluded_archived: vectors.excluded_terminal_or_archived,
        dream_complete,
        ordinary_perception_complete: read
            .foreign_audit_receipt(cid, ForeignAuditKind::Perception)
            .is_some(),
        foreign_ego_complete: read
            .foreign_audit_receipt(cid, ForeignAuditKind::Ego)
            .is_some(),
    };
    Ok(outcome)
}

#[cfg(test)]
mod tests {
    use super::*;
    use reliquary_container::{Container, FileKind};
    use reliquary_owner_session::records::foreign_memory::ForeignRetirementRequest;
    use reliquary_vectors::{EmbeddingEndpointError, EmbeddingMode, VectorNormalization};
    use serde_json::json;
    use std::sync::Mutex;
    struct Embedding(Mutex<usize>);
    impl EmbeddingEndpoint for Embedding {
        fn dimensions(&self) -> u32 {
            2
        }
        fn normalization(&self) -> VectorNormalization {
            VectorNormalization::L2
        }
        fn supports_bounded_embedding(&self) -> bool {
            true
        }
        fn embed(
            &self,
            _: EmbeddingMode,
            inputs: &[String],
        ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
            *self.0.lock().unwrap() += inputs.len();
            Ok(vec![vec![1.0, 0.0]; inputs.len()])
        }
        fn embed_bounded(
            &self,
            mode: EmbeddingMode,
            inputs: &[String],
            limit: usize,
        ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
            assert!(inputs.len() * 8 <= limit);
            self.embed(mode, inputs)
        }
    }
    struct General(Mutex<Vec<String>>);
    impl GeneralEndpoint for General {
        fn model(&self) -> &str {
            "synthetic-migration-apply"
        }
        fn complete_json(
            &self,
            _: &str,
            payload: &str,
            schema: &str,
            _: &Value,
        ) -> Result<Value, GeneralEndpointError> {
            self.0.lock().unwrap().push(schema.into());
            let input: Value = serde_json::from_str(payload).unwrap();
            Ok(match schema {
                "dream_pair_classification" => {
                    json!({"relation":"none","direction":"none","evidence":[]})
                }
                "foreign_missing_entity_mentions" => {
                    json!({"memories":{"m0":{"entity_mentions":[]}}})
                }
                "memory_web_audit_v3" => {
                    if input["active"]["ego"] == true {
                        json!({"ego":{"candidates":[{"subject":"Workshop","source_slots":[0]}],"lookups":[]},"perception":{"candidates":[],"lookups":[]}})
                    } else {
                        json!({"ego":{"candidates":[],"lookups":[]},"perception":{"candidates":[{"proposition":"The workshop has a blue door.","source_slots":[0],"participant_slots":[]}],"lookups":[]}})
                    }
                }
                "observation_synthesis_v2" => {
                    json!({"draft":{"proposition":"The workshop has a blue door.","status":"observed","time_scope":"unspecified","source_slots":[0],"participants":[]},"duplicate_slot":null})
                }
                "foreign_rel_ego_synthesis" => {
                    json!({"points":[{"statement":"The source describes a workshop with a blue door.","status":"observed","time_scope":"unspecified","support":[{"slot":0,"quote":"The workshop has a blue door."}]}]})
                }
                "foreign_rel_ego_verification" => {
                    json!({"checks":[{"point_id":0,"meaning":"supported","status":"supported","time_scope":"supported","attribution":"supported","hold_reason":""}]})
                }
                x => panic!("unexpected model schema {x}"),
            })
        }
    }
    struct Decision(Mutex<usize>);
    impl DecisionEndpoint for Decision {
        fn model(&self) -> &str {
            "synthetic-migration-decision"
        }
        fn evaluate(
            &self,
            state: &Value,
            questions: &Value,
        ) -> Result<Value, reliquary_switchboard::DecisionEndpointError> {
            *self.0.lock().unwrap() += 1;
            if state.get("foreign_memory").is_some() {
                assert_eq!(state["field"], "temporal_status");
                return Ok(
                    json!({"answers":{"label":{"type":"choice","choice":"unknown"},"evidence":{"type":"choice","choice":"none"}}}),
                );
            }
            assert!(questions.get("verify").is_some());
            let answers=questions.as_object().unwrap().keys().map(|key|(key.clone(),json!({"type":"choice","choice":if key=="verify"{"stands_as_written"}else{"no_material_effect"}}))).collect::<serde_json::Map<_,_>>();
            Ok(json!({"answers":answers}))
        }
    }
    #[test]
    fn foreign_apply_cold_reopen_reuses_every_stage_without_new_requests() {
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&dir).unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let original = Temp(dir.join(format!("foreign-apply-{nonce}-original.rel")));
        let migrated = Temp(dir.join(format!("foreign-apply-{nonce}-migration.rel")));
        drop(RelWriter::create_current_path(&original.0, [39; 16]).unwrap());
        let mut original_bytes = std::fs::read(&original.0).unwrap();
        let source = Container::open_writer_as(&original.0, FileKind::Reliquary).unwrap();
        drop(source.upgrade_foreign_copy(&migrated.0, None).unwrap());
        drop(source);
        assert_eq!(std::fs::read(&original.0).unwrap(), original_bytes);
        let source=serde_json::to_vec(&json!({"results":[{"id":"shared-1","memory":"The workshop has a blue door.","agent_id":"workshop","created_at":"2025-02-01T12:00:00Z","updated_at":"2025-02-02T12:00:00Z","categories":["project","constraints"],"embedding":[0.0,1.0]}]})).unwrap();
        let mapping=serde_json::to_vec(&json!({"source_namespace":"synthetic","source_flavor":"oss_v3","project_memory_ids":["shared-1"]})).unwrap();
        let general = General(Mutex::new(Vec::new()));
        let decision = Decision(Mutex::new(0));
        let embedding = Embedding(Mutex::new(0));
        let mut writer = RelWriter::open_path_current(&migrated.0).unwrap();
        let profile = crate::prepare_compatibility_profile(&embedding).unwrap();
        let profile = writer.publish_compatibility_profile(profile).unwrap();
        let token_count = |text: &str| text.len() as u64;
        let routes = ForeignApplyRoutes {
            classification: &decision,
            entity: &general,
            entity_extraction: &general,
            dream: &general,
            dream_verification: &general,
            audit: &general,
            ego: &general,
            audit_verification: &decision,
            embedding: &embedding,
            profile: Some(profile),
            token_count: &token_count,
            as_of: "2026-12-30",
            now_ns: 2000000000000000000,
        };
        let mut plan = prepare_mem0_migration(&source, &mapping, false).unwrap();
        let mut stage = MigrationWriter::Rel(&mut writer);
        let outcome = apply_foreign_owner(&mut plan, &mut stage, "operator", &routes)
            .unwrap()
            .remove(0);
        let outcome = outcome
            .complete
            .unwrap_or_else(|| panic!("batch held: {:?}", outcome.held));
        assert_eq!(outcome.admitted, 1);
        assert_eq!(outcome.entity_complete, 1);
        assert_eq!(outcome.vectors_ready, 1);
        assert_eq!(outcome.dream_complete, 1);
        assert!(outcome.ordinary_perception_complete && outcome.foreign_ego_complete);
        assert_eq!(plan.report.omitted_vectors, 1);
        let calls = (
            general.0.lock().unwrap().len(),
            *decision.0.lock().unwrap(),
            *embedding.0.lock().unwrap(),
        );
        assert!(calls.0 >= 5 && calls.1 >= 2 && calls.2 > 0);
        drop(writer);
        let mut writer = RelWriter::open_path_current(&migrated.0).unwrap();
        let mut plan = prepare_mem0_migration(&source, &mapping, false).unwrap();
        let mut stage = MigrationWriter::Rel(&mut writer);
        let replay = apply_foreign_owner(&mut plan, &mut stage, "operator", &routes)
            .unwrap()
            .remove(0);
        let replay = replay
            .complete
            .unwrap_or_else(|| panic!("batch held: {:?}", replay.held));
        assert_eq!(outcome.cohort, replay.cohort);
        assert_eq!(replay.admitted, 1);
        assert_eq!(
            calls,
            (
                general.0.lock().unwrap().len(),
                *decision.0.lock().unwrap(),
                *embedding.0.lock().unwrap()
            )
        );
        // Actual post-Dream derived revision and foreign audit evidence block
        // individual retirement until a joint verified transform exists.
        let capture = writer
            .read_session()
            .management_read()
            .foreign_audit_capture(outcome.cohort)
            .unwrap();
        let m = &capture.sources[0];
        let request = ForeignRetirementRequest {
            owner: capture.owner,
            memory: m.memory.id,
            expected_revision: m.memory.revision,
            body: m.memory.body_id,
            receipt_digest: m.receipt_digest,
        };
        drop(writer);
        let staged_before = std::fs::read(&migrated.0).unwrap();
        let mut writer = RelWriter::open_path_current(&migrated.0).unwrap();
        let version_before = writer.read_session().management_read().versions();
        assert!(writer.retire_foreign_memory("operator", request).is_err());
        assert!(
            writer
                .retire_foreign_memory(
                    "operator",
                    ForeignRetirementRequest {
                        expected_revision: 1,
                        ..request
                    }
                )
                .is_err()
        );
        assert_eq!(
            writer.read_session().management_read().versions(),
            version_before
        );
        drop(writer);
        assert_eq!(std::fs::read(&migrated.0).unwrap(), staged_before);
        assert_eq!(std::fs::read(&original.0).unwrap(), original_bytes);
        original_bytes.clear();
    }
    #[test]
    fn foreign_segmented_large_export_and_overlap_resume() {
        struct Temp(std::path::PathBuf);
        impl Drop for Temp {
            fn drop(&mut self) {
                let _ = std::fs::remove_file(&self.0);
            }
        }
        let dir = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        std::fs::create_dir_all(&dir).unwrap();
        let nonce = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let original = Temp(dir.join(format!("foreign-segmented-{nonce}-original.rel")));
        let staged = Temp(dir.join(format!("foreign-segmented-{nonce}-staged.rel")));
        drop(RelWriter::create_current_path(&original.0, [41; 16]).unwrap());
        reliquary_owner_session::prepare_foreign_staged_copy(
            &original.0,
            &staged.0,
            ForeignOwnerScope::Project,
        )
        .unwrap();
        let original_bytes = std::fs::read(&original.0).unwrap();
        let inputs = |ids: &[String]| {
            let results=ids.iter().map(|id|json!({"id":id,"memory":"The workshop has a blue door.","agent_id":"workshop","created_at":"2025-02-01T12:00:00Z","updated_at":"2025-02-02T12:00:00Z","categories":["project","constraints"],"embedding":[0.0,1.0]})).collect::<Vec<_>>();
            (serde_json::to_vec(&json!({"results":results})).unwrap(),serde_json::to_vec(&json!({"source_namespace":"large-fixture","source_flavor":"oss_v3","project_memory_ids":ids})).unwrap())
        };
        let general = General(Mutex::new(Vec::new()));
        let decision = Decision(Mutex::new(0));
        let embedding = Embedding(Mutex::new(0));
        let mut writer = RelWriter::open_path_current(&staged.0).unwrap();
        let profile = writer
            .publish_compatibility_profile(
                crate::prepare_compatibility_profile(&embedding).unwrap(),
            )
            .unwrap();
        let count = |s: &str| s.len() as u64;
        let routes = ForeignApplyRoutes {
            classification: &decision,
            entity: &general,
            entity_extraction: &general,
            dream: &general,
            dream_verification: &general,
            audit: &general,
            ego: &general,
            audit_verification: &decision,
            embedding: &embedding,
            profile: Some(profile),
            token_count: &count,
            as_of: "2026-12-30",
            now_ns: 2000000000000000000,
        };
        let mut ids = (0..130)
            .map(|i| format!("large-{i:03}"))
            .collect::<Vec<_>>();
        let (source, mapping) = inputs(&ids);
        let mut plan = prepare_mem0_migration(&source, &mapping, false).unwrap();
        plan.preview_owner(
            &writer.read_session().management_read(),
            "operator",
            MigrationDestination::Rel,
        )
        .unwrap();
        assert_eq!(
            plan.report
                .rel
                .batches
                .iter()
                .map(|b| b.members)
                .collect::<Vec<_>>(),
            [125, 5]
        );
        let mut stage = MigrationWriter::Rel(&mut writer);
        let outcomes = apply_foreign_owner(&mut plan, &mut stage, "operator", &routes).unwrap();
        assert_eq!(outcomes.len(), 2);
        assert_eq!(outcomes.iter().map(|r| r.new_births).sum::<usize>(), 130);
        assert!(
            outcomes.iter().all(|r| r.complete.is_some()),
            "held results: {outcomes:?}"
        );
        assert_eq!(
            outcomes
                .iter()
                .map(|r| r.complete.as_ref().unwrap().admitted)
                .sum::<usize>(),
            130
        );
        let cohorts = outcomes
            .iter()
            .map(|r| r.cohort.unwrap())
            .collect::<BTreeSet<_>>();
        let calls = (
            general.0.lock().unwrap().len(),
            *decision.0.lock().unwrap(),
            *embedding.0.lock().unwrap(),
        );
        drop(writer);
        let mut writer = RelWriter::open_path_current(&staged.0).unwrap();
        // Reorder the export and mapping; durable prior membership is exact,
        // irrespective of the new transport digest or row order.
        ids.reverse();
        let (source, mapping) = inputs(&ids);
        let mut plan = prepare_mem0_migration(&source, &mapping, false).unwrap();
        let results = apply_foreign_owner(
            &mut plan,
            &mut MigrationWriter::Rel(&mut writer),
            "operator",
            &routes,
        )
        .unwrap();
        assert!(results.iter().all(|r| r.complete.is_some()));
        assert_eq!(results.iter().map(|r| r.new_births).sum::<usize>(), 0);
        assert_eq!(
            results
                .iter()
                .map(|r| r.cohort.unwrap())
                .collect::<BTreeSet<_>>(),
            cohorts
        );
        assert_eq!(
            calls,
            (
                general.0.lock().unwrap().len(),
                *decision.0.lock().unwrap(),
                *embedding.0.lock().unwrap()
            )
        );
        // Intent-only cohort: interruption before receipt/birth. An overlap
        // missing one pending source cannot fabricate it or reassign membership.
        let pending = vec!["pending-a".to_owned(), "pending-b".to_owned()];
        let (source, mapping) = inputs(&pending);
        let mut plan = prepare_mem0_migration(&source, &mapping, false).unwrap();
        let read = writer.read_session().management_read();
        plan.preview_owner(&read, "operator", MigrationDestination::Rel)
            .unwrap();
        let mut batches = plan
            .prepared_batches(&read, "operator", MigrationDestination::Rel)
            .unwrap();
        let batch = batches.remove(0);
        let cohort = batch.cohort.unwrap();
        let cid = cohort.id();
        let prior_ids = cohort.member_ids().collect::<Vec<_>>();
        writer
            .begin_foreign_cohort("operator", cohort.clone())
            .unwrap();
        drop(writer);
        let mut writer = RelWriter::open_path_current(&staged.0).unwrap();
        let overlap = vec![pending[0].clone(), "healthy-new".into(), ids[0].clone()];
        let (source, mapping) = inputs(&overlap);
        let mut plan = prepare_mem0_migration(&source, &mapping, false).unwrap();
        let results = apply_foreign_owner(
            &mut plan,
            &mut MigrationWriter::Rel(&mut writer),
            "operator",
            &routes,
        )
        .unwrap();
        assert!(
            results
                .iter()
                .any(|r| r.cohort == Some(cid) && r.missing_source == 1 && r.complete.is_none())
        );
        assert_eq!(results.iter().filter(|r| r.complete.is_some()).count(), 2);
        let read = writer.read_session().management_read();
        for id in &prior_ids {
            assert_eq!(read.foreign_member_cohort(*id).unwrap().id(), cid);
            assert!(read.foreign_memory_receipt(*id).is_none());
        }
        let (source, mapping) = inputs(&pending);
        let mut plan = prepare_mem0_migration(&source, &mapping, false).unwrap();
        let results = apply_foreign_owner(
            &mut plan,
            &mut MigrationWriter::Rel(&mut writer),
            "operator",
            &routes,
        )
        .unwrap();
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].cohort, Some(cid));
        assert_eq!(results[0].complete.as_ref().unwrap().admitted, 2);
        assert_eq!(writer.read_session().management_read().memory_count(), 133);
        assert_eq!(std::fs::read(&original.0).unwrap(), original_bytes);
    }

    #[test]
    fn foreign_chunk_plan_is_deterministic_under_order_and_byte_bound() {
        let row = |i: u8, len: usize| (MemoryId([i; 32]), len);
        let input = vec![
            row(4, 32769),
            row(0, 14000),
            row(3, 500),
            row(2, 10000),
            row(1, 10000),
        ];
        let (chunks, held) = new_foreign_chunks(input.clone(), |r| r.0, |r| r.1);
        let (other, other_held) =
            new_foreign_chunks(input.into_iter().rev().collect(), |r| r.0, |r| r.1);
        assert_eq!(chunks, other);
        assert_eq!(held, other_held);
        assert_eq!(chunks.iter().map(Vec::len).collect::<Vec<_>>(), [2, 2]);
        assert_eq!(held.len(), 1);
        assert!(
            chunks
                .iter()
                .all(|c| c.iter().map(|r| r.1).sum::<usize>() <= FOREIGN_BATCH_TEXT_BYTES)
        );
    }
}
