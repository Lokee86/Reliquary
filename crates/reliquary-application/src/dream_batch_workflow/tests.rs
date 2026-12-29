use crate::*;
use reliquary_container::Container;
use reliquary_dream::{DreamClassifier, DreamVerificationPolicy, DreamVerifier};
use reliquary_memory_core::{MemoryDraft, MemoryId, MemoryStore};
use reliquary_owner_session::model::RelationKind;
use reliquary_owner_session::{
    DreamMemoryCut, GraphAdmission, PhySession, PhyWriter, RelSession, RelWriter,
};
use reliquary_switchboard::{GeneralEndpoint, GeneralEndpointError};
use serde_json::{Value, json};
use std::{
    fs,
    path::PathBuf,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};
static NEXT: AtomicU64 = AtomicU64::new(1);
struct Temp(PathBuf);
impl Temp {
    fn new() -> Self {
        let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        fs::create_dir_all(&dir).unwrap();
        Self(dir.join(format!(
            "batch-{}-{}.rel",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )))
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}
#[derive(Clone)]
struct Endpoint {
    relation: &'static str,
    verdict: &'static str,
}
impl GeneralEndpoint for Endpoint {
    fn model(&self) -> &str {
        "batch-model"
    }
    fn complete_json(
        &self,
        _: &str,
        payload: &str,
        schema: &str,
        _: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        if schema == "dream_pair_verification" {
            return Ok(
                json!({"relation_supported":self.verdict,"direction_supported":self.verdict,"evidence_supported":self.verdict}),
            );
        }
        let data: Value = serde_json::from_str(payload).unwrap();
        let direction = if self.relation == "supersedes" {
            if data["a"]["source_timestamp_ns"].as_i64() > data["b"]["source_timestamp_ns"].as_i64()
            {
                "a_to_b"
            } else {
                "b_to_a"
            }
        } else if self.relation == "none" {
            "none"
        } else {
            "undirected"
        };
        Ok(
            json!({"relation":self.relation,"direction":direction,"evidence":if self.relation=="none" {json!([])}else{json!([{"side":"a","quote":"Rollout"},{"side":"b","quote":"Rollout"}])}}),
        )
    }
}
fn memory(mutation: &str) -> MemoryDraft {
    MemoryDraft {
        title: "Rollout plan".into(),
        content: "Rollout evidence for this owner.".into(),
        category: "fact".into(),
        memory_type: "project".into(),
        authority_kind: "direct".into(),
        temporal_status: "current".into(),
        scope: "user".into(),
        lifecycle_state: "knowledge".into(),
        archived: false,
        parent_id: None,
        superseded_by: None,
        source_node_id: None,
        content_source_conversation_id: None,
        content_source_node_id: None,
        grounding_source_conversation_id: None,
        grounding_source_node_id: None,
        source_episode_id: None,
        source_ref: None,
        source_time_ns: Some(1),
        temporal_inference: None,
        mutation_id: mutation.into(),
        created_at_ns: 1,
        updated_at_ns: 1,
    }
}

fn graph(owner: [u8; 16]) -> GraphAdmission {
    GraphAdmission::for_replay(owner, [], [], [], [], [])
}
fn fixture(rel: bool) -> (Temp, [u8; 16], DreamMemoryCut, Vec<DreamMemoryCut>) {
    let path = Temp::new();
    let owner = [219; 16];
    if rel {
        drop(
            RelWriter::create_path(&path.0, reliquary_container::ReliquaryScope::Project, owner)
                .unwrap(),
        );
    } else {
        drop(PhyWriter::create_path(&path.0, owner).unwrap());
    }
    let mut c = Container::open_writer(&path.0).unwrap();
    let mut m = MemoryStore::open(&c).unwrap();
    let mut records = Vec::new();
    for n in 0..3 {
        let mut draft = memory(&format!("batch-{n}"));
        draft.source_time_ns = Some(n + 1);
        draft.updated_at_ns = n + 1;
        if n == 2 {
            draft.lifecycle_state = "extracted".into();
        }
        records.push(m.publish(&mut c, None, 0, draft).unwrap().revision.record);
    }
    if rel {
        let mut f = reliquary_freshness_store::FreshnessStore::open(&c).unwrap();
        for (n, r) in records.iter().enumerate() {
            f.create_birth(
                &mut c,
                reliquary_freshness_store::FreshnessMemoryId(r.id.0),
                if n == 2 { 3 } else { 1 },
                n != 2,
            )
            .unwrap();
        }
    }
    c.sync().unwrap();
    let cuts: Vec<_> = records
        .iter()
        .map(|r| DreamMemoryCut {
            id: r.id,
            revision: r.revision,
            body_id: r.body_id,
        })
        .collect();
    (path, owner, cuts[2], cuts[..2].to_vec())
}
fn begin(
    path: &Temp,
    owner: [u8; 16],
    rel: bool,
    source: DreamMemoryCut,
    candidates: Vec<DreamMemoryCut>,
) {
    if rel {
        RelWriter::open_path(&path.0, graph(owner), [], [])
            .unwrap()
            .begin_initial_dream_frontier("initial".into(), source, candidates, 501)
            .unwrap();
    } else {
        PhyWriter::open_path(&path.0, &graph(owner), [])
            .unwrap()
            .begin_initial_dream_frontier("initial".into(), source, candidates, 501)
            .unwrap();
    }
}
fn draft(
    path: &Temp,
    owner: [u8; 16],
    rel: bool,
    source: MemoryId,
    candidates: &[MemoryId],
    relation: &'static str,
    verdict: &'static str,
) -> DreamOrganizationDraft {
    let r;
    let p;
    let view = if rel {
        r = RelSession::open_path(&path.0, &graph(owner), [], []).unwrap();
        EntityOwnerSession::Rel(&r)
    } else {
        p = PhySession::open_path(&path.0, &graph(owner), []).unwrap();
        EntityOwnerSession::Phy(&p)
    };
    draft_dream_batch_organization(
        &view,
        owner,
        source,
        candidates,
        &DreamClassifier::new(Endpoint { relation, verdict }),
        Some(&DreamVerifier::new(Endpoint { relation, verdict })),
        DreamVerificationPolicy::default(),
    )
    .unwrap()
}
fn publish(
    path: &Temp,
    owner: [u8; 16],
    rel: bool,
    key: [u8; 32],
    draft: &DreamOrganizationDraft,
) -> Result<bool, DreamWorkflowError> {
    if rel {
        let mut w = RelWriter::open_path(&path.0, graph(owner), [], []).unwrap();
        commit_dream_batch(&mut DreamOwnerWriter::Rel(&mut w), owner, key, draft, 100)
    } else {
        let mut w = PhyWriter::open_path(&path.0, &graph(owner), []).unwrap();
        commit_dream_batch(&mut DreamOwnerWriter::Phy(&mut w), owner, key, draft, 100)
    }
}
fn settle(
    path: &Temp,
    owner: [u8; 16],
    rel: bool,
    source: MemoryId,
) -> Result<bool, DreamWorkflowError> {
    let empty = draft(path, owner, rel, source, &[], "none", "yes");
    if rel {
        let mut w = RelWriter::open_path(&path.0, graph(owner), [], []).unwrap();
        settle_initial_dream_cycle(
            &mut DreamOwnerWriter::Rel(&mut w),
            owner,
            "initial",
            &empty,
            501,
        )
    } else {
        let mut w = PhyWriter::open_path(&path.0, &graph(owner), []).unwrap();
        settle_initial_dream_cycle(
            &mut DreamOwnerWriter::Phy(&mut w),
            owner,
            "initial",
            &empty,
            501,
        )
    }
}

#[test]
fn native_import_retries_lifecycle_conflicts_in_candidate_order() {
    struct ConflictingProposal {
        calls: Arc<Mutex<Vec<i64>>>,
        persists: bool,
    }

    impl GeneralEndpoint for ConflictingProposal {
        fn model(&self) -> &str {
            "batch-model"
        }

        fn complete_json(
            &self,
            system: &str,
            payload: &str,
            schema: &str,
            definition: &Value,
        ) -> Result<Value, GeneralEndpointError> {
            let data: Value = serde_json::from_str(payload).unwrap();
            let candidate = data["a"]["source_timestamp_ns"]
                .as_i64()
                .unwrap()
                .min(data["b"]["source_timestamp_ns"].as_i64().unwrap());
            let mut calls = self.calls.lock().unwrap();
            let relation = match candidate {
                1 => "supersedes",
                2 if self.persists || calls.len() < 2 => "duplicate_of",
                2 => "none",
                _ => panic!("unexpected candidate"),
            };
            calls.push(candidate);
            Endpoint {
                relation,
                verdict: "yes",
            }
            .complete_json(system, payload, schema, definition)
        }
    }

    for persists in [false, true] {
        let (path, owner, source, candidates) = fixture(true);
        let ids: Vec<_> = candidates.iter().map(|candidate| candidate.id).collect();
        begin(&path, owner, true, source, candidates);
        let calls = Arc::new(Mutex::new(Vec::new()));
        let draft = {
            let rel = RelSession::open_path(&path.0, &graph(owner), [], []).unwrap();
            super::prepare_dream_batch(&EntityOwnerSession::Rel(&rel), owner, source.id, &ids)
                .unwrap()
                .evaluate_import(
                    &DreamClassifier::new(ConflictingProposal {
                        calls: calls.clone(),
                        persists,
                    }),
                    Some(&DreamVerifier::new(Endpoint {
                        relation: "none",
                        verdict: "yes",
                    })),
                    DreamVerificationPolicy::default(),
                )
                .unwrap()
        };

        let expected = if persists {
            &[1, 2, 1, 2, 1, 2][..]
        } else {
            &[1, 2, 1, 2][..]
        };
        assert_eq!(calls.lock().unwrap().as_slice(), expected);
        let publication = [15; 32];
        let cut = super::prepare_dream_batch_cut(owner, publication, &draft, 100).unwrap();
        assert_eq!(cut.pairs.len(), 2);
        assert_eq!(cut.pairs[0].kind, Some(RelationKind::Supersedes));
        assert!(!cut.pairs[0].rejected);
        assert_eq!(cut.pairs[1].kind, None);
        assert_eq!(cut.pairs[1].rejected, persists);
        assert!(publish(&path, owner, true, publication, &draft).unwrap());
        assert!(!publish(&path, owner, true, publication, &draft).unwrap());
    }
}
#[test]
fn dream_merges_large_duplicate_groups_with_only_verified_bridges() {
    use reliquary_graph::{NodeRef, RelationChange, RelationOrigin};
    use reliquary_owner_session::DreamBatchCut;

    let path = Temp::new();
    let owner = [219; 16];
    drop(
        RelWriter::create_path(&path.0, reliquary_container::ReliquaryScope::Project, owner)
            .unwrap(),
    );
    let component_size = 65;
    let cuts: Vec<_> = {
        let mut container = Container::open_writer(&path.0).unwrap();
        let mut memories = MemoryStore::open(&container).unwrap();
        let mut freshness = reliquary_freshness_store::FreshnessStore::open(&container).unwrap();
        let cuts = (0..=2 * component_size + 1)
            .map(|index| {
                let mut input = memory(&format!("separate-duplicate-components-{index}"));
                input.title = format!("Rollout plan {index}");
                input.source_time_ns = Some(index as i64);
                if index == 2 * component_size {
                    input.lifecycle_state = "extracted".into();
                }
                let record = memories
                    .publish(&mut container, None, 0, input)
                    .unwrap()
                    .revision
                    .record;
                freshness
                    .create_birth(
                        &mut container,
                        reliquary_freshness_store::FreshnessMemoryId(record.id.0),
                        1,
                        index != 2 * component_size,
                    )
                    .unwrap();
                DreamMemoryCut {
                    id: record.id,
                    revision: record.revision,
                    body_id: record.body_id,
                }
            })
            .collect();
        container.sync().unwrap();
        cuts
    };
    let source = cuts[2 * component_size];
    let pins = [cuts[1], cuts[component_size]];
    let ids = pins.map(|pin| pin.id);
    {
        let mut writer = RelWriter::open_path_current(&path.0).unwrap();
        for (index, component) in cuts[..2 * component_size]
            .chunks_exact(component_size)
            .enumerate()
        {
            let changes = component
                .windows(2)
                .map(|pair| RelationChange {
                    source: NodeRef::Memory(pair[1].id.0),
                    target: NodeRef::Memory(pair[0].id.0),
                    kind: RelationKind::DuplicateOf,
                    active: true,
                    origin: RelationOrigin::Dream,
                })
                .collect();
            assert!(
                writer
                    .commit_dream_batch(DreamBatchCut {
                        owner,
                        publication_id: [index as u8 + 40; 32],
                        graph_version: writer.dream_graph_version(),
                        observed: component.to_vec(),
                        pairs: Vec::new(),
                        changes,
                        lifecycles: Vec::new(),
                        updated_at_ns: 1,
                    })
                    .unwrap()
            );
        }
        writer
            .begin_initial_dream_frontier("initial".into(), source, pins.to_vec(), 501)
            .unwrap();
    }

    let topical = draft(&path, owner, true, source.id, &ids, "topical", "yes");
    assert_eq!(topical.observed_memories().len(), 3);

    let proposal = {
        let read = RelSession::open_path_current(&path.0).unwrap();
        let view = EntityOwnerSession::Rel(&read);
        let endpoint = Endpoint {
            relation: "duplicate_of",
            verdict: "yes",
        };
        let draft = super::prepare_dream_batch(&view, owner, source.id, &ids)
            .unwrap()
            .evaluate(
                &DreamClassifier::new(endpoint.clone()),
                Some(&DreamVerifier::new(endpoint)),
                DreamVerificationPolicy::default(),
            )
            .unwrap();
        let cut = super::prepare_dream_batch_cut(owner, [42; 32], &draft, 100).unwrap();
        assert_eq!(cut.observed, [source, pins[0], pins[1], cuts[0]]);
        assert!(cut.lifecycles.iter().any(|intent| {
            intent.memory_id == cuts[0].id && intent.lifecycle_state == "canonical"
        }));
        assert_eq!(cut.changes.len(), 2);
        assert!(cut.changes.iter().all(|change| change.active
            && change.kind == RelationKind::DuplicateOf
            && change.source == NodeRef::Memory(source.id.0)));
        for (pair, id) in cut.pairs.iter().zip(ids) {
            assert_eq!(pair.candidate, id);
            assert_eq!(pair.kind, Some(RelationKind::DuplicateOf));
            assert!(!pair.rejected);
        }
        draft
    };

    assert!(publish(&path, owner, true, [42; 32], &proposal).unwrap());
    assert!(settle(&path, owner, true, source.id).unwrap());
    let reopened = RelSession::open_path_current(&path.0).unwrap();
    let reopened_read = reopened.management_read();
    let members = reopened_read
        .dream_duplicate_members(source.id)
        .collect::<Result<Vec<_>, _>>()
        .unwrap();
    assert_eq!(members.len(), 131);
    assert_eq!(reopened.graph_relations().len(), 130);
    assert!(
        members
            .iter()
            .any(|record| { record.id == cuts[0].id && record.lifecycle_state == "canonical" })
    );
    assert_eq!(
        reopened.management_read().first_dream_pass(source.id),
        Some(("initial", true))
    );
    assert!(
        ids.into_iter()
            .all(|id| reopened.dream_pair_evaluated(source.id, id))
    );
    drop(reopened);
    // The next fixed capture starts from an already-wide component.
    use crate::dream_fixed_pool::{
        FixedDreamNext, FixedDreamRun, prepare_fixed_dream, publish_fixed_dream, save_fixed_dream,
        settle_fixed_dream, tests::profile,
    };
    use crate::live_processing::{begin_fixed_maintenance, enroll_dream_maintenance};
    use reliquary_owner_session::{FixedDreamScope, MemoryVectorRow};
    use std::collections::BTreeSet;
    let source = cuts[0].id;
    let candidate = cuts[2 * component_size + 1].id;
    let endpoint = Endpoint {
        relation: "duplicate_of",
        verdict: "yes",
    };
    let day = 86_400_000_000_000i64;
    let now = 100 * day;
    let (profile, pass) = {
        let mut writer = RelWriter::open_path_current(&path.0).unwrap();
        let profile = writer.publish_compatibility_profile(profile()).unwrap();
        let vectors: Vec<_> = [source, candidate]
            .into_iter()
            .map(|id| {
                let read = writer.read_session().management_read();
                let record = read.memory_record(id, None).unwrap();
                MemoryVectorRow {
                    memory_id: id,
                    revision: record.revision,
                    body_id: record.body_id,
                    vector: vec![1.0, 0.0],
                }
            })
            .collect();
        writer.publish_memory_vectors(profile, &vectors).unwrap();
        let source_row = writer
            .read_session()
            .management_read()
            .dream_maintenance_memory(source)
            .unwrap();
        let mut writer = DreamOwnerWriter::Rel(&mut writer);
        enroll_dream_maintenance(&mut writer, &[source_row], 45 * day).unwrap();
        let pass = begin_fixed_maintenance(&mut writer, source, now)
            .unwrap()
            .unwrap();
        (profile, pass)
    };
    let run = FixedDreamRun {
        scope: FixedDreamScope::Maintenance {
            pass,
            binding: [0; 32],
        },
        profile,
        model: endpoint.model(),
        route_policy: [0; 32],
    };
    let excluded: BTreeSet<_> = cuts
        .iter()
        .map(|row| row.id)
        .filter(|id| *id != source && *id != candidate)
        .collect();
    {
        let mut rel = RelWriter::open_path_current(&path.0).unwrap();
        let mut writer = DreamOwnerWriter::Rel(&mut rel);
        for _ in 0..2 {
            let FixedDreamNext::Evaluate(work) =
                prepare_fixed_dream(&mut writer, &run, &[source], &excluded).unwrap()
            else {
                panic!("one pending stage of the fixed comparison");
            };
            work.evaluate(
                &DreamClassifier::new(endpoint.clone()),
                &DreamVerifier::new(endpoint.clone()),
                1,
                || false,
                |id, rows| save_fixed_dream(&mut writer, id, rows),
            )
            .unwrap()
            .unwrap();
        }
    }
    {
        let mut rel = RelWriter::open_path_current(&path.0).unwrap();
        let mut writer = DreamOwnerWriter::Rel(&mut rel);
        let FixedDreamNext::Publish { capture, .. } =
            prepare_fixed_dream(&mut writer, &run, &[source], &excluded).unwrap()
        else {
            panic!("stored evaluations must resume without recomputation");
        };
        assert!(publish_fixed_dream(&mut writer, capture, &excluded, now).unwrap());
        settle_fixed_dream(&mut writer, capture, now).unwrap();
    }
    let reopened = RelSession::open_path_current(&path.0).unwrap();
    assert!(reopened.dream_pair_evaluated(source, candidate));
    assert_eq!(
        reopened
            .management_read()
            .dream_duplicate_members(candidate)
            .count(),
        132
    );
    assert_eq!(reopened.graph_relations().len(), 131);
}

#[path = "completion.rs"]
mod completion;
#[path = "publication.rs"]
mod publication;

#[path = "read_cost/tests.rs"]
mod read_cost;

#[path = "user_protection/tests.rs"]
mod user_protection;

#[path = "temporal_binding.rs"]
mod temporal_binding;
