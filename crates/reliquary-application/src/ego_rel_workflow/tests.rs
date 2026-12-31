use super::*;
use crate::ego_pending::EgoBatchKey;
use reliquary_ego::EgoCandidate;
use reliquary_memory_audit::OwnerCut;
use reliquary_switchboard::EmbeddingNormalization;
use serde_json::json;
use std::{
    collections::VecDeque,
    fs,
    path::Path,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

struct General {
    replies: Mutex<VecDeque<Result<Value, GeneralEndpointError>>>,
    calls: Mutex<Vec<String>>,
    verification_contract: Mutex<Option<[u8; 32]>>,
}

impl GeneralEndpoint for General {
    fn contract_digest(&self, operation: &str) -> Option<[u8; 32]> {
        if operation == "ego.rel_verify" {
            *self.verification_contract.lock().unwrap()
        } else {
            None
        }
    }
    fn model(&self) -> &str {
        "scripted"
    }

    fn complete_json(
        &self,
        _system_prompt: &str,
        _payload: &str,
        name: &str,
        _schema: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        self.calls.lock().unwrap().push(name.into());
        self.replies
            .lock()
            .unwrap()
            .pop_front()
            .expect("planned inference call")
    }
}

#[derive(Default)]
struct Embeddings(Mutex<usize>);

impl EmbeddingEndpoint for Embeddings {
    fn dimensions(&self) -> u32 {
        2
    }

    fn normalization(&self) -> EmbeddingNormalization {
        EmbeddingNormalization::None
    }

    fn embed(
        &self,
        mode: EmbeddingMode,
        inputs: &[String],
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        assert_eq!(mode, EmbeddingMode::Document);
        *self.0.lock().unwrap() += 1;
        Ok(vec![vec![1.0, 0.5]; inputs.len()])
    }
}

#[test]
fn rel_ego_reuses_accepted_stages_on_reopen_and_publishes_exact_quote() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&directory).unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = directory.join(format!(
        "ego-rel-stage-{}-{nonce}.sqlite",
        std::process::id()
    ));
    let run = EgoRun {
        phy: [1; 16],
        source: OwnerCut {
            owner_id: [2; 16],
            history_generation: [3; 32],
            frontier: 8,
        },
        kind: EgoRunKind::RelRecurring,
        memory_version: 17,
        route: [4; 32],
        contract: 1,
    };
    let key = EgoBatchKey {
        capture: [6; 32],
        ordinal: 0,
    };
    let text = "Prefer a simple example.";
    let cite = SourceCitation {
        owner_id: run.source.owner_id,
        history_generation: run.source.history_generation,
        source: SourceId::Memory([7; 32]),
        revision: 2,
        body_id: [8; 32],
        field: TextField::Content,
        start_byte: 5,
        end_byte: 5 + text.len() as u32,
    };
    let mut pending = EgoPendingWork::open(&path).unwrap();
    let batches = [pending
        .accept_batch(
            run,
            key,
            &[EgoCandidate {
                subject: "Examples".into(),
                sources: vec![cite],
            }],
        )
        .unwrap()];
    pending.seal(run).unwrap();
    let evidence = RelEgoEvidence {
        run,
        prior_revision: 0,
        current: BTreeMap::from([(cite, evidence(cite, 1, text.into()))]),
        historical: BTreeMap::new(),
    };
    let general = General {
        replies: Mutex::new(VecDeque::from([
            Ok(json!({"points": [{
                "statement": "Prefer a simple example.",
                "status": "requested",
                "time_scope": "current",
                "support": [{"slot": 0, "quote": "simple example"}]
            }]})),
            Err(GeneralEndpointError::HttpStatus(503)),
            Ok(json!({"checks": [{
                "point_id": 0,
                "meaning": "supported",
                "status": "supported",
                "time_scope": "supported",
                "attribution": "supported",
                "hold_reason": ""
            }]})),
        ])),
        calls: Mutex::default(),
        verification_contract: Mutex::default(),
    };
    let embedding = Embeddings::default();
    let routes = RelEgoRoutes {
        general: &general,
        embedding: &embedding,
        identity: run.route,
        embedding_profile: [5; 32],
        max_request_bytes: 32_768,
    };
    let work = || RelEgoWork {
        run,
        batches: &batches,
        prior: None,
        evidence: &evidence,
        as_of: "2026-11-27",
        verified_at_ns: 12,
    };
    assert!(matches!(
        prepare_rel_ego_publication(
            &routes,
            RelEgoWork {
                batches: &[],
                ..work()
            },
            &mut pending
        ),
        Err(RelEgoError::Pending(EgoPendingError::InvalidBinding))
    ));
    assert!(matches!(
        prepare_rel_ego_publication(&routes, work(), &mut pending),
        Err(RelEgoError::General(GeneralEndpointError::HttpStatus(503)))
    ));
    drop(pending);

    let mut pending = EgoPendingWork::open(&path).unwrap();
    let publication = prepare_rel_ego_publication(&routes, work(), &mut pending).unwrap();
    assert_eq!(
        publication,
        prepare_rel_ego_publication(&routes, work(), &mut pending).unwrap()
    );
    assert_eq!(
        general.calls.lock().unwrap().as_slice(),
        &[
            "reliquary_ego_rel_synthesize",
            "reliquary_ego_rel_verify",
            "reliquary_ego_rel_verify",
        ]
    );
    assert_eq!(*embedding.0.lock().unwrap(), 2);
    assert_eq!(publication.completion.unwrap().batch_ids, vec![key.id(run)]);
    let [
        EgoRelChange::Topic { id, .. },
        EgoRelChange::Point {
            change: EgoItemChange::Put(point),
            ..
        },
    ] = publication.changes.as_slice()
    else {
        panic!("expected one topic and verified point");
    };
    assert_eq!(point.topic_id, *id);
    assert_eq!(
        point.citations,
        vec![EgoCitation {
            start_byte: 14,
            end_byte: 28,
            ..owner_citation(cite).unwrap()
        }]
    );
    let embedding_stage = stage_key(
        routes.embedding_profile,
        "embed",
        &[],
        "",
        "[\"Examples\"]",
        "",
    );
    assert!(pending.stage(run, embedding_stage).unwrap().is_some());
    pending.clear_completed(run).unwrap();
    assert!(pending.stage(run, embedding_stage).unwrap().is_none());
    drop(pending);
    fs::remove_file(path).unwrap();
}

#[test]
fn rel_ego_verification_budget_survives_reopen_and_resumes_exact_stage() {
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&directory).unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = directory.join(format!(
        "ego-rel-verification-budget-{}-{nonce}.sqlite",
        std::process::id()
    ));
    let run = EgoRun {
        phy: [1; 16],
        source: OwnerCut {
            owner_id: [2; 16],
            history_generation: [3; 32],
            frontier: 8,
        },
        kind: EgoRunKind::RelRecurring,
        memory_version: 17,
        route: [4; 32],
        contract: 1,
    };
    let key = EgoBatchKey {
        capture: [6; 32],
        ordinal: 0,
    };
    let text = "Prefer a simple example.";
    let cite = SourceCitation {
        owner_id: run.source.owner_id,
        history_generation: run.source.history_generation,
        source: SourceId::Memory([7; 32]),
        revision: 2,
        body_id: [8; 32],
        field: TextField::Content,
        start_byte: 5,
        end_byte: 5 + text.len() as u32,
    };
    let mut pending = EgoPendingWork::open(&path).unwrap();
    let batches = [pending
        .accept_batch(
            run,
            key,
            &[EgoCandidate {
                subject: "Examples".into(),
                sources: vec![cite],
            }],
        )
        .unwrap()];
    pending.seal(run).unwrap();
    let evidence = RelEgoEvidence {
        run,
        prior_revision: 0,
        current: BTreeMap::from([(cite, evidence(cite, 1, text.into()))]),
        historical: BTreeMap::new(),
    };
    let general = General {
        replies: Mutex::new(VecDeque::from([
            Ok(json!({"points": [{
                "statement": "Prefer a simple example.",
                "status": "requested",
                "time_scope": "current",
                "support": [{"slot": 0, "quote": "simple example"}]
            }]})),
            Err(GeneralEndpointError::InvalidResponse(
                "private fixture provider detail",
            )),
            Ok(json!({"checks": []})),
            Ok(
                json!({"checks": [{"point_id": 12, "meaning": "supported", "status": "supported", "time_scope": "supported", "attribution": "supported", "hold_reason": ""}]}),
            ),
            Ok(
                json!({"checks": [{"point_id": 0, "meaning": "supported", "status": "supported", "time_scope": "supported", "attribution": "supported", "hold_reason": ""}], "replacement_checks": []}),
            ),
            Ok(json!({"checks": []})),
            Ok(json!({"checks": [{
                "point_id": 0,
                "meaning": "supported",
                "status": "supported",
                "time_scope": "supported",
                "attribution": "supported",
                "hold_reason": ""
            }]})),
        ])),
        calls: Mutex::default(),
        verification_contract: Mutex::default(),
    };
    let embedding = Embeddings::default();
    let routes = RelEgoRoutes {
        general: &general,
        embedding: &embedding,
        identity: run.route,
        embedding_profile: [5; 32],
        max_request_bytes: 32_768,
    };
    let work = || RelEgoWork {
        run,
        batches: &batches,
        prior: None,
        evidence: &evidence,
        as_of: "2026-11-27",
        verified_at_ns: 12,
    };
    assert!(matches!(
        prepare_rel_ego_publication(
            &routes,
            RelEgoWork {
                batches: &[],
                ..work()
            },
            &mut pending
        ),
        Err(RelEgoError::Pending(EgoPendingError::InvalidBinding))
    ));
    // Keep a distinct owner's held work as a regression for scoped resume.
    let other_run = EgoRun {
        source: OwnerCut {
            owner_id: [9; 16],
            ..run.source
        },
        ..run
    };
    pending.seal(other_run).unwrap();
    for _ in 0..4 {
        pending
            .record_verification_failure(
                other_run,
                [11; 32],
                RelVerificationCategory::ProviderSchema,
            )
            .unwrap();
    }
    let categories = [
        RelVerificationCategory::ProviderSchema,
        RelVerificationCategory::CheckCount,
        RelVerificationCategory::CheckBinding,
        RelVerificationCategory::Replacement,
    ];
    for (i, category) in categories.into_iter().enumerate() {
        let error = prepare_rel_ego_publication(&routes, work(), &mut pending).unwrap_err();
        let RelEgoError::Verification(failure) = error else {
            panic!("expected classified verification failure");
        };
        assert_eq!(failure.category, category);
        assert_eq!(failure.attempts, i as u32 + 1);
        assert_eq!(failure.held(), i == 3);
        drop(pending);
        pending = EgoPendingWork::open(&path).unwrap();
    }
    // This fifth poll must not make a request, even after restarting.
    assert!(matches!(
        prepare_rel_ego_publication(&routes, work(), &mut pending),
        Err(RelEgoError::Verification(failure)) if failure.held()
    ));
    assert_eq!(general.calls.lock().unwrap().len(), 5);
    *general.verification_contract.lock().unwrap() = Some([44; 32]);
    assert!(
        matches!(prepare_rel_ego_publication(&routes, work(), &mut pending),
        Err(RelEgoError::Verification(failure)) if failure.attempts == 1 && !failure.held())
    );
    *general.verification_contract.lock().unwrap() = None;
    assert!(
        matches!(prepare_rel_ego_publication(&routes, work(), &mut pending),
        Err(RelEgoError::Verification(failure)) if failure.held())
    );
    assert_eq!(general.calls.lock().unwrap().len(), 6);
    assert_eq!(pending.retry_held_rel_verification(run).unwrap(), 1);
    assert!(
        pending
            .verification_failure(other_run, [11; 32])
            .unwrap()
            .unwrap()
            .held()
    );
    let publication = prepare_rel_ego_publication(&routes, work(), &mut pending).unwrap();
    assert_eq!(
        publication,
        prepare_rel_ego_publication(&routes, work(), &mut pending).unwrap()
    );
    assert_eq!(
        general.calls.lock().unwrap().as_slice(),
        &[
            "reliquary_ego_rel_synthesize",
            "reliquary_ego_rel_verify",
            "reliquary_ego_rel_verify",
            "reliquary_ego_rel_verify",
            "reliquary_ego_rel_verify",
            "reliquary_ego_rel_verify",
            "reliquary_ego_rel_verify",
        ]
    );
    assert_eq!(*embedding.0.lock().unwrap(), 2);
    assert_eq!(publication.completion.unwrap().batch_ids, vec![key.id(run)]);
    let [
        EgoRelChange::Topic { id, .. },
        EgoRelChange::Point {
            change: EgoItemChange::Put(point),
            ..
        },
    ] = publication.changes.as_slice()
    else {
        panic!("expected one topic and verified point");
    };
    assert_eq!(point.topic_id, *id);
    assert_eq!(
        point.citations,
        vec![EgoCitation {
            start_byte: 14,
            end_byte: 28,
            ..owner_citation(cite).unwrap()
        }]
    );
    let embedding_stage = stage_key(
        routes.embedding_profile,
        "embed",
        &[],
        "",
        "[\"Examples\"]",
        "",
    );
    assert!(pending.stage(run, embedding_stage).unwrap().is_some());
    pending.clear_completed(run).unwrap();
    assert!(pending.stage(run, embedding_stage).unwrap().is_none());
    drop(pending);
    fs::remove_file(path).unwrap();
}

#[test]
fn changed_embedding_profile_reembeds_live_prior_points_for_replacement() {
    use reliquary_owner_session::EgoSummaryItem;
    let directory = Path::new(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&directory).unwrap();
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    let path = directory.join(format!(
        "ego-live-reembed-{}-{nonce}.sqlite",
        std::process::id()
    ));
    let run = EgoRun {
        phy: [1; 16],
        source: OwnerCut {
            owner_id: [2; 16],
            history_generation: [3; 32],
            frontier: 8,
        },
        kind: EgoRunKind::RelRecurring,
        memory_version: 17,
        route: [4; 32],
        contract: 1,
    };
    let general = General {
        replies: Mutex::default(),
        calls: Mutex::default(),
        verification_contract: Mutex::default(),
    };
    let embedding = Embeddings::default();
    let routes = RelEgoRoutes {
        general: &general,
        embedding: &embedding,
        identity: run.route,
        embedding_profile: [5; 32],
        max_request_bytes: 32768,
    };
    let topic_id = EgoTopicId([6; 16]);
    let old_point = EgoPoint {
        topic_id,
        statement: "Prior verified statement".into(),
        status: EgoPointStatus::Observed,
        time_scope: EgoTimeScope::Current,
        verified_at_ns: 1,
        citations: vec![],
        embedding: Some(EgoEmbedding::from_components([9; 32], &[0.2, 0.6])),
    };
    let prior = EgoRelSummary {
        revision: 1,
        points: BTreeMap::from([(
            EgoPointId([7; 16]),
            EgoSummaryItem {
                revision: 1,
                value_revision: 1,
                value: old_point.clone(),
                tombstone: None,
            },
        )]),
        ..Default::default()
    };
    let evidence = RelEgoEvidence {
        run,
        prior_revision: 1,
        current: BTreeMap::new(),
        historical: BTreeMap::new(),
    };
    let mut pending = EgoPendingWork::open(&path).unwrap();
    pending.seal(run).unwrap();
    let mut session = RelPreparation {
        routes: &routes,
        run,
        pending: &mut pending,
        vectors: BTreeMap::new(),
    };
    let (live, suppressed) = session
        .existing_points(topic_id, Some(&prior), &evidence)
        .unwrap();
    assert!(suppressed.is_empty());
    assert_eq!(
        live[0].embedding.as_ref().unwrap().profile_id,
        routes.embedding_profile
    );
    assert_eq!(*embedding.0.lock().unwrap(), 1);
    assert_eq!(prior.points[&EgoPointId([7; 16])].value, old_point);
    drop(session);
    drop(pending);
    let mut pending = EgoPendingWork::open(&path).unwrap();
    let mut resumed = RelPreparation {
        routes: &routes,
        run,
        pending: &mut pending,
        vectors: BTreeMap::new(),
    };
    let (live, _) = resumed
        .existing_points(topic_id, Some(&prior), &evidence)
        .unwrap();
    assert_eq!(
        live[0].embedding.as_ref().unwrap().profile_id,
        routes.embedding_profile
    );
    assert_eq!(*embedding.0.lock().unwrap(), 1);
    drop(resumed);
    drop(pending);
    fs::remove_file(path).unwrap();
}
