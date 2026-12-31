use super::*;
use crate::entity_processing::{EntityStages, EntityTargets};
use reliquary_owner_session::{
    GraphAdmission, RelWriter,
    model::{
        EpisodeBoundary, MemoryDraft, MemoryEntityMentionKey, MemoryEntityResolutionStatus,
        MemoryId, MemoryRoutingField, MemoryRoutingMention, MemoryRoutingMetadata, MemorySourceRef,
        MemoryTextField,
    },
};
use reliquary_switchboard::{
    DecisionEndpoint, DecisionEndpointError, GeneralEndpointError, RuntimeEndpointFailure,
};
use serde_json::{Value, json};
use std::{
    path::PathBuf,
    sync::atomic::AtomicUsize,
    time::{Duration, Instant},
};

struct Fixture {
    root: PathBuf,
    path: PathBuf,
    keys: Vec<MemoryEntityMentionKey>,
    ids: Vec<MemoryId>,
}

impl Fixture {
    fn new(rows: &[(&str, &[&str])]) -> Self {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join(".test-tmp")
            .join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("parallel-entity.rel");
        drop(RelWriter::create_current_path(&path, [84; 16]).unwrap());
        let gateway = Gateway::new();
        let owner = gateway
            .mount_writable_reliquary(
                &path,
                &GraphAdmission::for_replay([84; 16], [], [], [], [], []),
                [],
                [],
            )
            .unwrap();
        let actor = gateway.instance("fixture", [owner], []).unwrap();
        let mut queue = actor
            .open_conversation_queue(&root.join("queue"), owner)
            .unwrap();
        let routes = rows
            .iter()
            .enumerate()
            .map(|(index, (text, mentions))| {
                let conversation = format!("parallel-{index}");
                let submission = crate::SubmissionId::new("accepted").unwrap();
                let id = crate::ConversationSubmissionId::new(&conversation, submission.clone())
                    .unwrap();
                actor
                    .submit_conversation(&mut queue, &conversation, submission, *text, 0)
                    .unwrap();
                let revision = queue.conversation_revision(&conversation);
                actor
                    .finalize_conversation_submission(
                        &mut queue,
                        &id,
                        revision,
                        crate::FinalizeCapture {
                            branch_id: "main".into(),
                            parent_node_id: None,
                            committed_timestamp_ns: 1,
                            verified_principal_id: "fixture".into(),
                        },
                    )
                    .unwrap();
                let episode = actor
                    .finalize_conversation_episode(
                        owner,
                        &conversation,
                        "accepted",
                        "accepted",
                        EpisodeBoundary::Explicit,
                        2,
                    )
                    .unwrap();
                let record = actor
                    .with_rel_writer(owner, |writer| {
                        writer.publish_direct_memory(
                            "fixture",
                            MemoryDraft {
                                title: format!("fixture {index}"),
                                content: (*text).into(),
                                category: "fact".into(),
                                memory_type: "semantic".into(),
                                authority_kind: "direct".into(),
                                temporal_status: "current".into(),
                                scope: "project".into(),
                                lifecycle_state: "accepted".into(),
                                archived: false,
                                parent_id: None,
                                superseded_by: None,
                                source_node_id: Some("accepted".into()),
                                content_source_conversation_id: Some(conversation.clone()),
                                content_source_node_id: Some("accepted".into()),
                                grounding_source_conversation_id: None,
                                grounding_source_node_id: None,
                                source_episode_id: None,
                                source_ref: Some(MemorySourceRef {
                                    owner_id: crate::hex(&[84; 16]),
                                    principal_id: Some("fixture".into()),
                                    source_episode_id: episode.0,
                                    source_node_id: "accepted".into(),
                                    content_source_conversation_id: Some(conversation.clone()),
                                    content_source_node_id: Some("accepted".into()),
                                    grounding_source_conversation_id: None,
                                    grounding_source_node_id: None,
                                }),
                                source_time_ns: Some(1),
                                temporal_inference: None,
                                mutation_id: conversation,
                                created_at_ns: 1,
                                updated_at_ns: 1,
                            },
                        )
                    })
                    .unwrap()
                    .unwrap()
                    .record;
                MemoryRoutingMetadata {
                    memory_id: record.id,
                    body_id: record.body_id,
                    mentions: mentions
                        .iter()
                        .map(|&name| {
                            let start = text.find(name).unwrap();
                            MemoryRoutingMention {
                                field: MemoryRoutingField::Content,
                                start_byte: start.try_into().unwrap(),
                                end_byte: (start + name.len()).try_into().unwrap(),
                                text: name.into(),
                            }
                        })
                        .collect(),
                }
            })
            .collect::<Vec<_>>();
        drop(queue);
        drop(actor);
        drop(gateway);
        let keys = routes
            .iter()
            .flat_map(|route| {
                route.mentions.iter().map(|span| MemoryEntityMentionKey {
                    memory_id: route.memory_id.0,
                    field: MemoryTextField::Content,
                    start_byte: span.start_byte,
                    end_byte: span.end_byte,
                })
            })
            .collect();
        let ids = routes.iter().map(|route| route.memory_id).collect();
        let mut writer = RelWriter::open_path_current(&path).unwrap();
        for route in routes {
            writer.publish_memory_routing(route).unwrap();
        }
        drop(writer);
        Self {
            root,
            path,
            keys,
            ids,
        }
    }

    fn open(&self) -> (Gateway, OwnerId, Instance, EntityTargets) {
        let gateway = Gateway::new();
        let owner = gateway
            .mount_writable_reliquary(
                &self.path,
                &GraphAdmission::for_replay([84; 16], [], [], [], [], []),
                [],
                [],
            )
            .unwrap();
        let actor = gateway.instance("fixture", [owner], []).unwrap();
        let targets = vec![(owner, self.ids.clone())];
        (gateway, owner, actor, targets)
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
        let _ = std::fs::remove_dir(&self.root);
    }
}

#[derive(Default)]
struct Mock {
    calls: AtomicUsize,
    admissions: AtomicUsize,
    initial_started: AtomicUsize,
    active: AtomicUsize,
    peak: AtomicUsize,
    frontier: usize,
    rate_limit: AtomicBool,
    no_creates: bool,
}

impl GeneralEndpoint for Mock {
    fn model(&self) -> &str {
        "configured-general"
    }

    fn complete_json(
        &self,
        _: &str,
        input: &str,
        schema: &str,
        _: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        let input: Value = serde_json::from_str(input).unwrap();
        assert!(
            input["mention"]["text"].as_str().is_some(),
            "each request must carry exactly one mention"
        );
        if schema == "entity_admission" {
            self.admissions.fetch_add(1, Ordering::Relaxed);
            let kind = if input["content"].as_str().unwrap().contains("distinct") {
                "service"
            } else {
                "repository"
            };
            return Ok(
                json!({"decision":"create_new","reason":"persistent_artifact",
                "promotion_policy":"immediate","entity_kind":kind,"entity_summary":"A continuing engineering artifact."}),
            );
        }
        assert_eq!(schema, "entity_resolution");
        self.calls.fetch_add(1, Ordering::Relaxed);
        let ordinal = self.initial_started.fetch_add(1, Ordering::Release);
        if ordinal < self.frontier {
            let active = self.active.fetch_add(1, Ordering::AcqRel) + 1;
            self.peak.fetch_max(active, Ordering::Relaxed);
            let deadline = Instant::now() + Duration::from_secs(10);
            while self.peak.load(Ordering::Acquire) < self.frontier && Instant::now() < deadline {
                std::thread::sleep(Duration::from_millis(2));
            }
            self.active.fetch_sub(1, Ordering::Release);
        }
        if input["mention"]["text"] == "Vega"
            && input["content"].as_str().unwrap().contains("primary")
            && self.rate_limit.load(Ordering::Relaxed)
        {
            return Err(GeneralEndpointError::Backpressure {
                message: "synthetic 429".into(),
                retry_after: Some(Duration::from_secs(42)),
            });
        }
        let distinct = input["content"].as_str().unwrap().contains("distinct");
        Ok(
            json!({"decision": if self.no_creates { "unresolved" } else { "create_new" },
            "reason": if self.no_creates { "insufficient_evidence" } else { "context_conflict_new_identity" },
            "target_candidate_index":0,"identity_relation":if self.no_creates { "uncertain" } else { "related_distinct" },
            "mention_kind":if distinct { "service" } else { "repository" }}),
        )
    }
}

#[derive(Default)]
struct DecisionMock(AtomicUsize);

impl DecisionEndpoint for DecisionMock {
    fn model(&self) -> &str {
        "configured-decision"
    }

    fn evaluate(&self, input: &Value, questions: &Value) -> Result<Value, DecisionEndpointError> {
        assert_eq!(questions["resolution"]["type"], "choice");
        let text = input["content"].as_str().unwrap();
        let candidate = input["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .position(|row| {
                row["canonical_name"] == input["mention"]["text"] && row["kind"] == "repository"
            });
        if !matches!(input["mention"]["text"].as_str(), Some("Atlas" | "Vega"))
            || candidate.is_none()
        {
            return Ok(json!({}));
        }
        self.0.fetch_add(1, Ordering::Relaxed);
        if text.contains("distinct") {
            return Ok(json!({"answers":{"resolution":{"type":"choice","choice":"create_new"}}}));
        }
        let key = format!("candidate_{}", candidate.unwrap());
        Ok(
            json!({"answers":{"resolution":{"type":"choice","choice":key,
            "probabilities":{ (key):0.99,"unresolved":0.01 }}}}),
        )
    }
}

fn stages<'a>(
    actor: &'a Instance,
    owner: OwnerId,
    stop: &'a AtomicBool,
    live: &'a ProcessingLive,
) -> EntityStages<'a> {
    EntityStages {
        instance: actor,
        source: owner,
        open_import: None,
        stop,
        live,
    }
}

fn independent_live() -> ProcessingLive {
    ProcessingLive {
        rel: Arc::new(LiveWork::default()),
        phy: Arc::new(LiveWork::default()),
        reference: OperationReference::new(),
        insomnia_stop: Mutex::new(None),
    }
}

#[test]
fn entity_resolution_parallel_rechecks_same_surface_before_publication() {
    let fixture = Fixture::new(&[
        ("Atlas and Orion are repositories.", &["Atlas", "Orion"]),
        ("Atlas is the same repository.", &["Atlas"]),
        ("Atlas is a distinct network service.", &["Atlas"]),
    ]);
    let (gateway, owner, actor, targets) = fixture.open();
    let general = Arc::new(Mock {
        frontier: 4,
        ..Mock::default()
    });
    let general_route = general.clone() as Arc<dyn GeneralEndpoint>;
    let decision = Arc::new(DecisionMock::default());
    let decision_route = decision.clone() as Arc<dyn DecisionEndpoint>;
    let stop = AtomicBool::new(false);
    let live = independent_live();
    let (progress, _) = stages(&actor, owner, &stop, &live)
        .resolve(&targets, Some(&general_route), Some(&decision_route), 16, 4)
        .unwrap();
    assert_eq!((progress.completed, progress.pending), (4, 0));
    assert_eq!(general.peak.load(Ordering::Relaxed), 4);
    assert_eq!(
        decision.0.load(Ordering::Relaxed),
        2,
        "stale siblings must reconsider the newly published Atlas evidence"
    );
    actor
        .with_writable_reliquary(owner, |rel| {
            let read = rel.management_read();
            let status = |i: usize| read.mention(fixture.keys[i]).unwrap().status.clone();
            assert!(matches!(
                status(0),
                MemoryEntityResolutionStatus::Resolved { .. }
            ));
            match (status(0), status(2)) {
                (
                    MemoryEntityResolutionStatus::Resolved {
                        entity_id: first, ..
                    },
                    MemoryEntityResolutionStatus::Resolved {
                        entity_id: second, ..
                    },
                ) => assert_eq!(first, second),
                otherwise => panic!("same identity did not resolve: {otherwise:?}"),
            }
            assert!(matches!(
                status(3),
                MemoryEntityResolutionStatus::Unresolved { .. }
            ));
            for key in &fixture.keys {
                assert_eq!(read.mention(*key).unwrap().revision, 1);
            }
        })
        .unwrap();
    let prior = general.calls.load(Ordering::Relaxed);
    drop(actor);
    drop(gateway);
    let (_gateway, owner, actor, targets) = fixture.open();
    let (progress, _) = stages(&actor, owner, &stop, &live)
        .resolve(&targets, Some(&general_route), Some(&decision_route), 16, 4)
        .unwrap();
    assert_eq!((progress.completed, progress.pending), (4, 0));
    assert_eq!(general.calls.load(Ordering::Relaxed), prior);
    assert_eq!(decision.0.load(Ordering::Relaxed), 2);
}

#[test]
fn entity_resolution_wave_preserves_provider_failure_over_local_timeout() {
    struct MixedFailure(u16);
    impl GeneralEndpoint for MixedFailure {
        fn model(&self) -> &str {
            "mixed-failure-fixture"
        }
        fn complete_json(
            &self,
            _: &str,
            input: &str,
            schema: &str,
            _: &Value,
        ) -> Result<Value, GeneralEndpointError> {
            assert_eq!(schema, "entity_resolution");
            let input: Value = serde_json::from_str(input).unwrap();
            Err(if input["mention"]["text"] == "Atlas" {
                GeneralEndpointError::LocalCapacityTimeout
            } else {
                assert_eq!(input["mention"]["text"], "Vega");
                GeneralEndpointError::HttpStatus(self.0)
            })
        }
    }

    for status in [400, 429, 403] {
        let fixture = Fixture::new(&[("Atlas and Vega are repositories.", &["Atlas", "Vega"])]);
        let (_gateway, owner, actor, targets) = fixture.open();
        let route = Arc::new(MixedFailure(status)) as Arc<dyn GeneralEndpoint>;
        let stop = AtomicBool::new(false);
        let live = independent_live();
        let error = stages(&actor, owner, &stop, &live)
            .resolve(&targets, Some(&route), None, 16, 2)
            .unwrap_err();
        assert!(
            matches!(error, GatewayError::EntityInference { failure: RuntimeEndpointFailure::HttpStatus(actual), .. } if actual == status)
        );
        actor
            .with_writable_reliquary(owner, |rel| {
                let read = rel.management_read();
                for key in &fixture.keys {
                    assert!(read.mention(*key).is_none());
                }
            })
            .unwrap();
    }
}

#[test]
fn entity_resolution_parallel_keeps_settled_prefix_after_429() {
    fn run(interrupt: bool) -> Vec<(bool, u32)> {
        let fixture = Fixture::new(&[
            ("Orion is a repository.", &["Orion"]),
            ("Vega is the primary repository.", &["Vega"]),
            ("Vega is the same repository.", &["Vega"]),
            ("Rigel is an unrelated repository.", &["Rigel"]),
        ]);
        let (gateway, owner, actor, targets) = fixture.open();
        let general = Arc::new(Mock {
            frontier: 4,
            rate_limit: AtomicBool::new(interrupt),
            ..Mock::default()
        });
        let route = general.clone() as Arc<dyn GeneralEndpoint>;
        let decision = Arc::new(DecisionMock::default()) as Arc<dyn DecisionEndpoint>;
        let stop = AtomicBool::new(false);
        let live = independent_live();
        let initial = stages(&actor, owner, &stop, &live).resolve(
            &targets,
            Some(&route),
            Some(&decision),
            16,
            4,
        );
        if interrupt {
            assert!(
                matches!(initial.unwrap_err(), GatewayError::EntityInference {
                failure: RuntimeEndpointFailure::Backpressure { retry_after: Some(delay) }, ..
            } if delay == Duration::from_secs(42))
            );
            actor
                .with_writable_reliquary(owner, |rel| {
                    let read = rel.management_read();
                    assert_eq!(read.mention(fixture.keys[0]).unwrap().revision, 1);
                    // Both the related and unrelated later calls completed, but
                    // neither may advance durable publication past the first gap.
                    for key in &fixture.keys[1..] {
                        assert!(read.mention(*key).is_none());
                    }
                })
                .unwrap();
            general.rate_limit.store(false, Ordering::Relaxed);
        } else {
            let (progress, _) = initial.unwrap();
            assert_eq!((progress.completed, progress.pending), (4, 0));
        }
        assert_eq!(general.peak.load(Ordering::Relaxed), 4);
        let before_resume = general.calls.load(Ordering::Relaxed);
        drop(actor);
        drop(gateway);
        let (_gateway, owner, actor, targets) = fixture.open();
        let (progress, _) = stages(&actor, owner, &stop, &live)
            .resolve(&targets, Some(&route), Some(&decision), 16, 4)
            .unwrap();
        assert_eq!((progress.completed, progress.pending), (4, 0));
        if interrupt {
            assert!(general.calls.load(Ordering::Relaxed) >= before_resume + 3);
        } else {
            assert_eq!(general.calls.load(Ordering::Relaxed), before_resume);
        }
        actor
            .with_writable_reliquary(owner, |rel| {
                let read = rel.management_read();
                let entity = |key| match read.mention(key).unwrap().status {
                    MemoryEntityResolutionStatus::Resolved { entity_id, .. } => entity_id,
                    ref status => panic!("expected a resolved mention: {status:?}"),
                };
                let primary = entity(fixture.keys[1]);
                assert_ne!(entity(fixture.keys[0]), primary);
                assert_ne!(entity(fixture.keys[3]), primary);
                assert_eq!(entity(fixture.keys[2]), primary);
                fixture
                    .keys
                    .iter()
                    .map(|&key| (entity(key) == primary, read.mention(key).unwrap().revision))
                    .collect()
            })
            .unwrap()
    }
    assert_eq!(run(true), run(false));
}

#[test]
fn entity_decision_refusal_is_held_with_exact_route_and_durable_prefix() {
    struct RejectDecision {
        reject: AtomicBool,
        calls: AtomicUsize,
        healthy: DecisionMock,
    }
    impl DecisionEndpoint for RejectDecision {
        fn model(&self) -> &str {
            "fixture-decision-refusal"
        }
        fn supports_choice_probabilities(&self) -> bool {
            true
        }
        fn evaluate(
            &self,
            input: &Value,
            questions: &Value,
        ) -> Result<Value, DecisionEndpointError> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            if self.reject.load(Ordering::Relaxed) {
                return Err(DecisionEndpointError::ProviderRejected(
                    reliquary_switchboard::ProviderRejection {
                        status: 403,
                        category: reliquary_switchboard::ProviderRejectionCategory::Unclassified,
                        request_correlation: None,
                    },
                ));
            }
            self.healthy.evaluate(input, questions)
        }
    }
    let fixture = Fixture::new(&[
        ("Atlas is a repository.", &["Atlas"]),
        ("Atlas is the same repository.", &["Atlas"]),
    ]);
    let (gateway, owner, actor, targets) = fixture.open();
    let general = Arc::new(Mock::default());
    let general_route = general.clone() as Arc<dyn GeneralEndpoint>;
    let decision = Arc::new(RejectDecision {
        reject: AtomicBool::new(true),
        calls: AtomicUsize::new(0),
        healthy: DecisionMock::default(),
    });
    let route = decision.clone() as Arc<dyn DecisionEndpoint>;
    let stop = AtomicBool::new(false);
    let live = independent_live();
    let error = stages(&actor, owner, &stop, &live)
        .resolve(&targets, Some(&general_route), Some(&route), 16, 1)
        .unwrap_err();
    let mut report = ProcessingReport {
        state: ProcessingState::Running,
        import_id: Some("fixture".into()),
        insomnia: InsomniaProgress::default(),
        stages: import_stages(ImportProcessingTarget::Ready),
        live_stages: Vec::new(),
        retry: None,
        provider_retry_ms: None,
        blocked: None,
    };
    let held = live.finish_failure(&mut report, error).unwrap();
    assert_eq!(held.state, ProcessingState::Held);
    assert!(held.retry.is_none());
    let blocked = serde_json::to_value(held.blocked.unwrap()).unwrap();
    assert_eq!(blocked["stage"], "entity_resolution");
    assert_eq!(blocked["route"], "decision");
    assert_eq!(blocked["provider_status"], 403);
    assert_eq!(blocked["provider_category"], "unclassified");
    assert_eq!(blocked["retryable"], false);
    assert_eq!(blocked["stage_counts"]["completed"], 1);
    assert_eq!(blocked["stage_counts"]["pending"], 1);
    assert_eq!(decision.calls.load(Ordering::Relaxed), 1);
    let before = general.calls.load(Ordering::Relaxed);
    decision.reject.store(false, Ordering::Relaxed);
    drop(actor);
    drop(gateway);
    let (_gateway, owner, actor, targets) = fixture.open();
    let (progress, _) = stages(&actor, owner, &stop, &live)
        .resolve(&targets, Some(&general_route), Some(&route), 16, 1)
        .unwrap();
    assert_eq!((progress.completed, progress.pending), (2, 0));
    assert_eq!(
        general.calls.load(Ordering::Relaxed),
        before,
        "settled first mention must not be replayed"
    );
    assert_eq!(decision.calls.load(Ordering::Relaxed), 2);
}
