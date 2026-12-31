use super::*;
use crate::{
    GeneralEndpoint, GeneralEndpointError, HostCredentialBinding, HostedInferenceIdentity,
    NativeImportFormat, NativeImportPlan, Rel, TrustedHostAdmission,
};
use reliquary_owner_session::{RelWriter, model::EpisodeId};
use reliquary_switchboard::{
    EmbeddingEndpoint, EmbeddingEndpointError, EmbeddingMode, EmbeddingNormalization,
    HostedEmbeddingInputSemantics,
};
use serde_json::{Value, json};
use std::sync::Arc;

struct Endpoint {
    calls: Arc<Mutex<BTreeMap<String, usize>>>,
    release: Arc<AtomicBool>,
}
impl GeneralEndpoint for Endpoint {
    fn model(&self) -> &str {
        "fixture"
    }
    fn complete_json(
        &self,
        _: &str,
        input: &str,
        name: &str,
        schema: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        assert_eq!(name, "insomnia_authority_disposition_ledger");
        let key = if input.contains("first fixture") {
            "first"
        } else if input.contains("second fixture") {
            "second"
        } else {
            panic!("held episode sent inference")
        };
        *self.calls.lock().unwrap().entry(key.into()).or_default() += 1;
        if key == "second" && !self.release.load(Ordering::Acquire) {
            return Err(GeneralEndpointError::Backpressure {
                message: "fixture pause".into(),
                retry_after: Some(Duration::from_secs(15)),
            });
        }
        let mut turns = serde_json::Map::new();
        for id in schema["properties"]["turns"]["required"]
            .as_array()
            .unwrap()
        {
            turns.insert(id.as_str().unwrap().to_owned(),json!([{
                "disposition":"omit","authority_kind":"none","category":"none","type":"none","lifecycle":"none",
                "proposition":"","authority_source_node_id":"","grounding_source_node_id":"","reason":"temporary fixture"
            }]));
        }
        Ok(json!({"turns":turns,"evidence_requests":[]}))
    }
}
struct Embedding;
impl EmbeddingEndpoint for Embedding {
    fn model(&self) -> Option<&str> {
        Some("fixture")
    }
    fn dimensions(&self) -> u32 {
        2
    }
    fn normalization(&self) -> EmbeddingNormalization {
        EmbeddingNormalization::L2
    }
    fn supports_bounded_embedding(&self) -> bool {
        true
    }
    fn embed_bounded(
        &self,
        mode: EmbeddingMode,
        inputs: &[String],
        _max_response_bytes: usize,
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        self.embed(mode, inputs)
    }
    fn embed(
        &self,
        _: EmbeddingMode,
        inputs: &[String],
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        Ok(vec![vec![1.0, 0.0]; inputs.len()])
    }
}

#[test]
fn reopened_lifecycle_finishes_eligible_work_and_preserves_isolated_hold() {
    fs::create_dir_all(".test-tmp").unwrap();
    let temp = tempfile::tempdir_in(".test-tmp").unwrap();
    let rel_path = temp.path().join("fixture.rel");
    let source = temp.path().join("fixture.json");
    let rel = Rel::create(&rel_path).unwrap();
    let open = || {
        let gateway = Gateway::new();
        let rel = Rel::open(&rel_path).unwrap();
        let owner = gateway.mount_rel(&rel, true).unwrap();
        let token = "lifecycle-fixture-credential-01234567890123456789";
        let (adapter, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
            "fixture",
            token,
            [OwnerGrant::OperateRel(owner)],
        )])
        .install(&gateway)
        .unwrap();
        let instance = adapter.authenticate(token).unwrap();
        (gateway, owner, instance)
    };
    drop(rel);
    fs::write(&source,json!({
        "schema":"reliquary-native-live-2day-v1","window_start":"1970-01-01T00:00:01Z","window_end_exclusive":"1970-01-01T00:00:04Z",
        "conversations":[{"id":"a","title":"First"},{"id":"b","title":"Second"},{"id":"c","title":"Held"}],
        "turns":[
            {"conversation_id":"a","id":"a1","role":"user","timestamp_ns":1000000001i64,"content":"first fixture","branch_id":"main","canonical":true},
            {"conversation_id":"b","id":"b1","role":"user","timestamp_ns":2000000000i64,"content":"second fixture","branch_id":"main","canonical":true},
            {"conversation_id":"c","id":"c1","role":"user","timestamp_ns":3000000000i64,"content":"held fixture","branch_id":"main","canonical":true}
        ],
        "branches":[{"conversation_id":"a","id":"main","leaf_node_id":"a1","canonical":true},{"conversation_id":"b","id":"main","leaf_node_id":"b1","canonical":true},{"conversation_id":"c","id":"main","leaf_node_id":"c1","canonical":true}],
        "episodes":[{"conversation_id":"a","start_node_id":"a1","end_node_id":"a1","turn_count":1},{"conversation_id":"b","start_node_id":"b1","end_node_id":"b1","turn_count":1},{"conversation_id":"c","start_node_id":"c1","end_node_id":"c1","turn_count":1}]
    }).to_string()).unwrap();
    let (gateway, owner, instance) = open();
    let staged = instance
        .stage_native_import(
            owner,
            NativeImportPlan::from_path(&source, NativeImportFormat::Normalized, None).unwrap(),
        )
        .unwrap();
    drop(instance);
    drop(gateway);
    {
        let mut writer = RelWriter::open_path_current(&rel_path).unwrap();
        let id = staged
            .episode_ids
            .iter()
            .copied()
            .map(EpisodeId)
            .max_by_key(|id| {
                writer
                    .read_session()
                    .episode(*id)
                    .unwrap()
                    .source_through_ns
            })
            .unwrap();
        let now = i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
        .unwrap();
        let claim = writer
            .claim_native_import_episode(
                &staged.import_id,
                id,
                "fixture hold",
                now,
                120_000_000_000,
            )
            .unwrap();
        assert_eq!(claim.turns[0].content, "held fixture");
        writer
            .hold_native_import_claim(
                &staged.import_id,
                &claim,
                now + 1,
                "synthetic review exception".into(),
                None,
            )
            .unwrap();
    }
    let calls = Arc::new(Mutex::new(BTreeMap::new()));
    let release = Arc::new(AtomicBool::new(false));
    let runtime = || {
        ConfiguredRuntime::hosted(
            Arc::new(Endpoint {
                calls: calls.clone(),
                release: release.clone(),
            }),
            Arc::new(Embedding),
            HostedInferenceIdentity::new(
                "fixture",
                "fixture",
                "fixture",
                "fixture",
                2,
                HostedEmbeddingInputSemantics::Shared,
                EmbeddingNormalization::L2,
            )
            .unwrap(),
        )
        .unwrap()
    };
    let lifecycle = ImportLifecycle::new(temp.path()).unwrap();
    let mut request = ImportLifecycleRequest {
        owner,
        import_id: staged.import_id.clone(),
        destination: None,
        plan: ImportLifecyclePlan::default(),
        resume_paused: false,
    };
    let (gateway, _, instance) = open();
    let stop = AtomicBool::new(false);
    let started = std::time::Instant::now();
    let status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime(),
            &request,
            &stop,
            |_, report, _| {
                if started.elapsed() > Duration::from_secs(30)
                    || report.is_some_and(|report| {
                        report.insomnia.complete == 1 && report.insomnia.retrying > 0
                    })
                {
                    stop.store(true, Ordering::Release);
                }
            },
        )
        .unwrap();
    assert_eq!(status.disposition, ImportLifecycleDisposition::Paused);
    assert_eq!(
        instance
            .processing_status(owner, Some(&request.import_id))
            .unwrap()
            .complete,
        1
    );
    drop(instance);
    drop(gateway);
    drop(lifecycle);
    // A different Gateway and re-opened profile must recover the exact journal
    // without the original source, and cannot resend the completed first Episode.
    fs::remove_file(source).unwrap();
    let (gateway, _, instance) = open();
    let lifecycle = ImportLifecycle::new(temp.path()).unwrap();
    assert_eq!(
        lifecycle
            .status(&instance, &request)
            .unwrap()
            .unwrap()
            .disposition,
        ImportLifecycleDisposition::Paused
    );
    let pause = instance
        .processing_status(owner, Some(&request.import_id))
        .unwrap()
        .provider_pause;
    assert!(
        pause.is_some(),
        "the selected provider cooldown survives reopening"
    );
    let calls_before_resume = calls.lock().unwrap()["second"];
    release.store(true, Ordering::Release);
    request.resume_paused = true;
    let status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime(),
            &request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(status.disposition, ImportLifecycleDisposition::Complete);
    assert_eq!(status.phase, ImportLifecyclePhase::Complete);
    let foreground = status
        .foreground
        .as_ref()
        .expect("immutable foreground receipt");
    assert!(foreground.completed_with_outstanding);
    let insomnia = foreground
        .stages
        .iter()
        .find(|stage| stage.stage == "insomnia")
        .unwrap();
    assert_eq!(
        (insomnia.completed, insomnia.deferred, insomnia.held),
        (1, 1, 1)
    );
    assert!(!status.background.as_ref().unwrap().native_import_complete);
    let progress = instance
        .processing_status(owner, Some(&request.import_id))
        .unwrap();
    assert_eq!(
        (progress.complete, progress.held, progress.pending),
        (1, 1, 0)
    );
    assert_eq!(calls.lock().unwrap()["first"], 1);
    assert_eq!(calls.lock().unwrap()["second"], calls_before_resume);
    assert_eq!(
        lifecycle
            .status(&instance, &request)
            .unwrap()
            .unwrap()
            .foreground,
        status.foreground
    );
    // Stage a distinct later import into the exact same REL before touching
    // the held tail. Its own receipt must not overwrite the first import.
    let next_source = temp.path().join("next.json");
    fs::write(&next_source, json!({
        "schema":"reliquary-native-live-2day-v1","window_start":"1970-01-01T00:00:05Z","window_end_exclusive":"1970-01-01T00:00:07Z",
        "conversations":[{"id":"later","title":"Later"}],
        "turns":[{"conversation_id":"later","id":"later1","role":"user","timestamp_ns":5000000001i64,"content":"first fixture later","branch_id":"main","canonical":true}],
        "branches":[{"conversation_id":"later","id":"main","leaf_node_id":"later1","canonical":true}],
        "episodes":[{"conversation_id":"later","start_node_id":"later1","end_node_id":"later1","turn_count":1}]
    }).to_string()).unwrap();
    let next = instance
        .stage_native_import(
            owner,
            NativeImportPlan::from_path(&next_source, NativeImportFormat::Normalized, None)
                .unwrap(),
        )
        .unwrap();
    let next_request = ImportLifecycleRequest {
        owner,
        import_id: next.import_id,
        destination: None,
        plan: ImportLifecyclePlan::default(),
        resume_paused: false,
    };
    let next_status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime(),
            &next_request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(
        next_status.disposition,
        ImportLifecycleDisposition::Complete
    );
    assert_eq!(
        lifecycle
            .status(&instance, &request)
            .unwrap()
            .unwrap()
            .foreground,
        status.foreground
    );
    request.resume_paused = false;
    let before_background = calls.lock().unwrap().clone();
    if let Some(delay) = instance
        .processing_status(owner, Some(&request.import_id))
        .unwrap()
        .next_retry_ms
    {
        std::thread::sleep(Duration::from_millis(delay.saturating_add(100)));
    }
    let tail = lifecycle
        .run_background(
            &gateway,
            &instance,
            &runtime(),
            &request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(
        tail.foreground, status.foreground,
        "background must not rewrite foreground receipt"
    );
    assert_eq!(tail.background.as_ref().unwrap().held_episodes, 1);
    let after_background = calls.lock().unwrap().clone();
    assert_eq!(after_background["first"], before_background["first"]);
    assert_eq!(after_background["second"], before_background["second"] + 1);
    assert!(!after_background.contains_key("held"));
    assert_eq!(
        instance
            .processing_status(owner, Some(&request.import_id))
            .unwrap()
            .complete,
        2
    );
    assert_eq!(
        lifecycle
            .status(&instance, &next_request)
            .unwrap()
            .unwrap()
            .foreground,
        next_status.foreground
    );
}

struct FlakyEmbedding(Arc<AtomicBool>);
impl EmbeddingEndpoint for FlakyEmbedding {
    fn model(&self) -> Option<&str> {
        Some("fixture")
    }
    fn dimensions(&self) -> u32 {
        2
    }
    fn normalization(&self) -> EmbeddingNormalization {
        EmbeddingNormalization::L2
    }
    fn supports_bounded_embedding(&self) -> bool {
        true
    }
    fn embed_bounded(
        &self,
        mode: EmbeddingMode,
        inputs: &[String],
        _max_response_bytes: usize,
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        self.embed(mode, inputs)
    }
    fn embed(
        &self,
        _: EmbeddingMode,
        inputs: &[String],
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        if self.0.load(Ordering::Acquire) {
            Ok(vec![vec![1.0, 0.0]; inputs.len()])
        } else {
            Err(EmbeddingEndpointError::HttpStatus(429))
        }
    }
}

#[test]
fn later_stage_retry_journal_survives_reopen_without_reextracting() {
    fs::create_dir_all(".test-tmp").unwrap();
    let temp = tempfile::tempdir_in(".test-tmp").unwrap();
    let rel_path = temp.path().join("fixture.rel");
    let source = temp.path().join("fixture.json");
    drop(Rel::create(&rel_path).unwrap());
    let open = || {
        let gateway = Gateway::new();
        let owner = gateway
            .mount_rel(&Rel::open(&rel_path).unwrap(), true)
            .unwrap();
        let token = "lifecycle-vector-fixture-credential-01234567890123456789";
        let (adapter, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
            "fixture",
            token,
            [OwnerGrant::OperateRel(owner)],
        )])
        .install(&gateway)
        .unwrap();
        let instance = adapter.authenticate(token).unwrap();
        (gateway, owner, instance)
    };
    fs::write(&source,json!({
        "schema":"reliquary-native-live-2day-v1","window_start":"1970-01-01T00:00:01Z","window_end_exclusive":"1970-01-01T00:00:04Z",
        "conversations":[{"id":"a","title":"First"}],
        "turns":[{"conversation_id":"a","id":"a1","role":"user","timestamp_ns":1000000001i64,"content":"first fixture","branch_id":"main","canonical":true}],
        "branches":[{"conversation_id":"a","id":"main","leaf_node_id":"a1","canonical":true}],
        "episodes":[{"conversation_id":"a","start_node_id":"a1","end_node_id":"a1","turn_count":1}]
    }).to_string()).unwrap();
    let (gateway, owner, instance) = open();
    let staged = instance
        .stage_native_import(
            owner,
            NativeImportPlan::from_path(&source, NativeImportFormat::Normalized, None).unwrap(),
        )
        .unwrap();
    let calls = Arc::new(Mutex::new(BTreeMap::new()));
    let allow = Arc::new(AtomicBool::new(false));
    let runtime = || {
        ConfiguredRuntime::hosted(
            Arc::new(Endpoint {
                calls: calls.clone(),
                release: Arc::new(AtomicBool::new(true)),
            }),
            Arc::new(FlakyEmbedding(allow.clone())),
            HostedInferenceIdentity::new(
                "fixture",
                "fixture",
                "fixture",
                "fixture",
                2,
                HostedEmbeddingInputSemantics::Shared,
                EmbeddingNormalization::L2,
            )
            .unwrap(),
        )
        .unwrap()
    };
    let lifecycle = ImportLifecycle::new(temp.path()).unwrap();
    let mut request = ImportLifecycleRequest {
        owner,
        import_id: staged.import_id,
        destination: None,
        plan: ImportLifecyclePlan::default(),
        resume_paused: false,
    };
    let stop = AtomicBool::new(false);
    let status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime(),
            &request,
            &stop,
            |status, _, _| {
                if status.disposition == ImportLifecycleDisposition::Deferred {
                    stop.store(true, Ordering::Release);
                }
            },
        )
        .unwrap();
    assert_eq!(status.disposition, ImportLifecycleDisposition::Paused);
    assert_eq!(status.retry_counts.get("vectors"), Some(&1), "{status:?}");
    assert!(status.retry_at_unix_ms.is_some());
    assert_eq!(
        instance
            .processing_status(owner, Some(&request.import_id))
            .unwrap()
            .complete,
        1
    );
    assert_eq!(calls.lock().unwrap()["first"], 1);
    drop(instance);
    drop(gateway);
    drop(lifecycle);
    fs::remove_file(source).unwrap();
    let (gateway, _, instance) = open();
    let lifecycle = ImportLifecycle::new(temp.path()).unwrap();
    assert_eq!(
        lifecycle.status(&instance, &request).unwrap().unwrap(),
        status
    );
    allow.store(true, Ordering::Release);
    request.resume_paused = true;
    let completed = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime(),
            &request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(
        completed.disposition,
        ImportLifecycleDisposition::Complete,
        "{completed:?}"
    );
    assert_eq!(completed.retry_counts.get("vectors"), Some(&1));
    assert_eq!(
        calls.lock().unwrap()["first"],
        1,
        "a completed Episode must not be extracted after later-stage recovery"
    );
    assert_eq!(
        instance
            .native_import_status(owner, &request.import_id)
            .unwrap()
            .unwrap()
            .state,
        NativeImportState::Completed
    );
}

struct HoldRoute;
impl GeneralEndpoint for HoldRoute {
    fn model(&self) -> &str {
        "fixture"
    }
    fn complete_json(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        Err(GeneralEndpointError::Backpressure {
            message: "fixture admission holder".into(),
            retry_after: Some(Duration::from_secs(2)),
        })
    }
}
#[test]
fn shared_phy_lease_contention_waits_without_consuming_retry_budget() {
    fs::create_dir_all(".test-tmp").unwrap();
    let temp = tempfile::tempdir_in(".test-tmp").unwrap();
    let source = temp.path().join("fixture.json");
    let a = Rel::create(temp.path().join("a.rel")).unwrap();
    let b = Rel::create(temp.path().join("b.rel")).unwrap();
    let phy = crate::Phylactery::create(temp.path().join("shared.phy")).unwrap();
    let gateway = Gateway::new();
    let a = gateway.mount_rel(&a, true).unwrap();
    let b = gateway.mount_rel(&b, true).unwrap();
    let phy = gateway.mount_phylactery(&phy, true).unwrap();
    let token = "shared-phy-lifecycle-fixture-credential-01234567890123456789";
    let (adapter, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
        "fixture",
        token,
        [
            OwnerGrant::OperateRel(a),
            OwnerGrant::OperateRel(b),
            OwnerGrant::OperatePhylactery(phy),
        ],
    )])
    .install(&gateway)
    .unwrap();
    let instance = adapter.authenticate(token).unwrap();
    fs::write(&source,json!({
        "schema":"reliquary-native-live-2day-v1","window_start":"1970-01-01T00:00:01Z","window_end_exclusive":"1970-01-01T00:00:04Z",
        "conversations":[{"id":"a","title":"First"}],
        "turns":[{"conversation_id":"a","id":"a1","role":"user","timestamp_ns":1000000001i64,"content":"first fixture","branch_id":"main","canonical":true}],
        "branches":[{"conversation_id":"a","id":"main","leaf_node_id":"a1","canonical":true}],
        "episodes":[{"conversation_id":"a","start_node_id":"a1","end_node_id":"a1","turn_count":1}]
    }).to_string()).unwrap();
    let source_plan =
        || NativeImportPlan::from_path(&source, NativeImportFormat::Normalized, None).unwrap();
    let first = instance.stage_native_import(a, source_plan()).unwrap();
    let second = instance.stage_native_import(b, source_plan()).unwrap();
    let identity = || {
        HostedInferenceIdentity::new(
            "fixture",
            "fixture",
            "fixture",
            "fixture",
            2,
            HostedEmbeddingInputSemantics::Shared,
            EmbeddingNormalization::L2,
        )
        .unwrap()
    };
    let holder =
        ConfiguredRuntime::hosted(Arc::new(HoldRoute), Arc::new(Embedding), identity()).unwrap();
    let active = instance
        .start_import_processing_unattended(
            a,
            &holder,
            ProcessOptions {
                import_id: Some(first.import_id.clone()),
                destination: Some(phy),
                ..Default::default()
            },
            false,
        )
        .unwrap();
    let calls = Arc::new(Mutex::new(BTreeMap::new()));
    let runtime = ConfiguredRuntime::hosted(
        Arc::new(Endpoint {
            calls: calls.clone(),
            release: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Embedding),
        identity(),
    )
    .unwrap();
    let lifecycle = ImportLifecycle::new(temp.path()).unwrap();
    let mut request = ImportLifecycleRequest {
        owner: b,
        import_id: second.import_id,
        destination: Some(phy),
        plan: ImportLifecyclePlan::default(),
        resume_paused: false,
    };
    let stop = AtomicBool::new(false);
    let paused = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime,
            &request,
            &stop,
            |status, _, _| {
                if status.diagnostic_code.as_deref() == Some("processing_lease_busy") {
                    stop.store(true, Ordering::Release);
                }
            },
        )
        .unwrap();
    assert_eq!(paused.disposition, ImportLifecycleDisposition::Paused);
    assert!(
        paused.retry_counts.is_empty(),
        "lease contention causes no provider failure"
    );
    assert!(calls.lock().unwrap().is_empty());
    active.request_stop();
    let _ = active.join().unwrap();
    request.resume_paused = true;
    let complete = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime,
            &request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(complete.disposition, ImportLifecycleDisposition::Complete);
    assert!(complete.retry_counts.is_empty());
    assert_eq!(calls.lock().unwrap()["first"], 1);
    assert_eq!(
        instance
            .processing_status(a, Some(&first.import_id))
            .unwrap()
            .complete,
        0
    );
}

#[test]
fn detached_unrelated_mount_does_not_block_managed_lifecycle() {
    fs::create_dir_all(".test-tmp").unwrap();
    let temp = tempfile::tempdir_in(".test-tmp").unwrap();
    let rel = Rel::create(temp.path().join("selected.rel")).unwrap();
    let phy = crate::Phylactery::create(temp.path().join("selected.phy")).unwrap();
    let extra = crate::Phylactery::create(temp.path().join("inspection.phy")).unwrap();
    let gateway = Gateway::new();
    let rel = gateway.mount_rel(&rel, true).unwrap();
    let phy = gateway.mount_phylactery(&phy, true).unwrap();
    let extra = gateway.mount_phylactery(&extra, false).unwrap();
    let token = "managed-mount-fixture-credential-01234567890123456789";
    let (adapter, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
        "fixture",
        token,
        [
            OwnerGrant::OperateRel(rel),
            OwnerGrant::OperatePhylactery(phy),
        ],
    )])
    .install(&gateway)
    .unwrap();
    let instance = adapter.authenticate(token).unwrap();
    let rejection = gateway
        .require_dedicated_import_gateway(&instance, rel, phy)
        .unwrap_err();
    assert_eq!(rejection.kind(), ProductErrorKind::Conflict);
    gateway.detach_read_only_phylactery(extra).unwrap();
    gateway
        .require_dedicated_import_gateway(&instance, rel, phy)
        .unwrap();
}

#[test]
fn managed_stage_receipt_distinguishes_completed_held_and_dependency_deferred_owners() {
    let perception = [
        ManagedOwnerOutcome::complete(),
        ManagedOwnerOutcome::held("fixture_hold"),
    ];
    let ego = [
        ManagedOwnerOutcome::complete(),
        ManagedOwnerOutcome::dependency_deferred(),
    ];
    let p = managed_stage_receipt("perception", &perception);
    let e = managed_stage_receipt("ego", &ego);
    assert_eq!((p.completed, p.held, p.deferred), (1, 1, 0));
    assert_eq!((e.completed, e.held, e.deferred), (1, 0, 1));
    assert_ne!(perception[1].disposition, ManagedOwnerDisposition::Complete);
    assert_ne!(ego[1].disposition, ManagedOwnerDisposition::Complete);
}

#[test]
fn all_held_native_import_does_not_claim_managed_ego_or_audit_completion() {
    fs::create_dir_all(".test-tmp").unwrap();
    let temp = tempfile::tempdir_in(".test-tmp").unwrap();
    let rel_path = temp.path().join("all-held.rel");
    let phy_path = temp.path().join("all-held.phy");
    let source = temp.path().join("held.json");
    drop(Rel::create(&rel_path).unwrap());
    drop(crate::Phylactery::create(&phy_path).unwrap());
    let open = || {
        let gateway = Gateway::new();
        let owner = gateway
            .mount_rel(&Rel::open(&rel_path).unwrap(), true)
            .unwrap();
        let phy = gateway
            .mount_phylactery(&crate::Phylactery::open(&phy_path).unwrap(), true)
            .unwrap();
        let token = "all-held-managed-fixture-local-credential-0123456789";
        let (admission, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
            "fixture",
            token,
            [
                OwnerGrant::ManageRel(owner),
                OwnerGrant::OperateRel(owner),
                OwnerGrant::OperatePhylactery(phy),
            ],
        )])
        .install(&gateway)
        .unwrap();
        let instance = admission.authenticate(token).unwrap();
        (gateway, owner, phy, instance)
    };
    fs::write(&source, json!({
        "schema":"reliquary-native-live-2day-v1","window_start":"1970-01-01T00:00:01Z","window_end_exclusive":"1970-01-01T00:00:03Z",
        "conversations":[{"id":"held","title":"Held"}],
        "turns":[{"conversation_id":"held","id":"h1","role":"user","timestamp_ns":1000000001i64,"content":"held fixture","branch_id":"main","canonical":true}],
        "branches":[{"conversation_id":"held","id":"main","leaf_node_id":"h1","canonical":true}],
        "episodes":[{"conversation_id":"held","start_node_id":"h1","end_node_id":"h1","turn_count":1}]
    }).to_string()).unwrap();
    let (gateway, owner, phy, instance) = open();
    let staged = instance
        .stage_native_import(
            owner,
            NativeImportPlan::from_path(&source, NativeImportFormat::Normalized, None).unwrap(),
        )
        .unwrap();
    drop(instance);
    drop(gateway);
    {
        let mut writer = RelWriter::open_path_current(&rel_path).unwrap();
        let episode = EpisodeId(staged.episode_ids[0]);
        let now = i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
        .unwrap();
        let claim = writer
            .claim_native_import_episode(
                &staged.import_id,
                episode,
                "fixture hold",
                now,
                120_000_000_000,
            )
            .unwrap();
        writer
            .hold_native_import_claim(
                &staged.import_id,
                &claim,
                now + 1,
                "synthetic review exception".into(),
                None,
            )
            .unwrap();
    }
    let calls = Arc::new(Mutex::new(BTreeMap::new()));
    let runtime = ConfiguredRuntime::hosted(
        Arc::new(Endpoint {
            calls: calls.clone(),
            release: Arc::new(AtomicBool::new(true)),
        }),
        Arc::new(Embedding),
        HostedInferenceIdentity::new(
            "fixture",
            "fixture",
            "fixture",
            "fixture",
            2,
            HostedEmbeddingInputSemantics::Shared,
            EmbeddingNormalization::L2,
        )
        .unwrap(),
    )
    .unwrap();
    let (gateway, _, _, instance) = open();
    let lifecycle = ImportLifecycle::new(temp.path()).unwrap();
    let request = ImportLifecycleRequest {
        owner,
        import_id: staged.import_id,
        destination: Some(phy),
        plan: ImportLifecyclePlan {
            perception: true,
            ego: true,
        },
        resume_paused: false,
    };
    let status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime,
            &request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(status.disposition, ImportLifecycleDisposition::Complete);
    let receipt = status.foreground.as_ref().unwrap();
    assert!(receipt.completed_with_outstanding);
    assert!(
        receipt
            .perception
            .iter()
            .chain(&receipt.ego)
            .all(
                |outcome| outcome.disposition == ManagedOwnerDisposition::DependencyDeferred
                    && outcome.diagnostic_code.as_deref() == Some("native_dependency_deferred")
            )
    );
    assert!(
        calls.lock().unwrap().is_empty(),
        "no accepted source work must not dispatch managed or held inference"
    );
    drop(instance);
    drop(gateway);
    let (_, _, _, instance) = open();
    assert_eq!(
        lifecycle
            .status(&instance, &request)
            .unwrap()
            .unwrap()
            .foreground,
        status.foreground
    );
}

// The same valid ledger/wording and managed discovery/synthesis wire forms as
// the existing configured import and mounted Ego acceptance fixtures. Unlike
// the omission-only fixture, every accepted source produces a REL fact and a
// PHY preference, both carrying exact source quotations.
const MANAGED_PROJECT: [&str; 3] = [
    "Amber releases use a checklist.",
    "Bronze releases require a review.",
    "Cobalt releases include a manifest.",
];
const MANAGED_PRIVATE: [&str; 3] = [
    "I prefer morning meetings.",
    "I prefer concise notes.",
    "I prefer metric measurements.",
];

struct ManagedLifecycleEndpoint {
    calls: Arc<Mutex<Vec<String>>>,
}
impl GeneralEndpoint for ManagedLifecycleEndpoint {
    fn model(&self) -> &str {
        "fixture"
    }
    fn complete_json(
        &self,
        _: &str,
        input: &str,
        name: &str,
        schema: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        self.calls.lock().unwrap().push(name.into());
        let packet: Value = serde_json::from_str(input).unwrap();
        let slot_for = |id: &str| match id {
            "accepted-a" => 0,
            "accepted-b" => 1,
            "accepted-late" => 2,
            other => panic!("unexpected source inference: {other}"),
        };
        let clause = |category, kind, text| {
            json!({
                "disposition":"retain","authority_kind":"direct","category":category,"type":kind,
                "lifecycle":"current","proposition":text,"authority_source_node_id":"",
                "grounding_source_node_id":"","reason":"direct source statement"
            })
        };
        let candidate = |id, category, kind, ownership, title, text| {
            json!({
                "authority_kind":"direct","category":category,"memory_type":kind,"temporal_status":"current",
                "ownership":ownership,"title":title,"content":text,"source_node_id":id,
                "source_quote":text,"authority_source":null,"grounding_source":null,"routing_mentions":[]
            })
        };
        let supported = json!({"judgment":"supported","hold_reason":""});
        Ok(match name {
            "insomnia_authority_disposition_ledger" => {
                let id = schema["properties"]["turns"]["required"][0]
                    .as_str()
                    .unwrap();
                let i = slot_for(id);
                json!({"turns":{(id):[clause("fact","project",MANAGED_PROJECT[i]),clause("preference","communication",MANAGED_PRIVATE[i])]},"evidence_requests":[]})
            }
            "insomnia_memory_ownership" => json!({"ownership":{"g000":"project","g001":"user"}}),
            "insomnia_memory_wording" => {
                let id = schema["properties"]["candidates"]["items"]["properties"]["source_node_id"]["enum"][0].as_str().unwrap();
                let i = slot_for(id);
                json!({"candidates":[candidate(id,"fact","project","project",format!("Release {i}"),MANAGED_PROJECT[i]),
                    candidate(id,"preference","communication","user",format!("Preference {i}"),MANAGED_PRIVATE[i])]})
            }
            "insomnia_memory_entity_mentions" => {
                let memories = packet["memories"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|row| {
                        (
                            row["memory_key"].as_str().unwrap().to_owned(),
                            json!({"entity_mentions":[]}),
                        )
                    })
                    .collect::<serde_json::Map<_, _>>();
                json!({"memories":memories})
            }
            "dream_pair_classification" => {
                json!({"relation":"none","direction":"none","evidence":[]})
            }
            "dream_pair_verification" => {
                json!({"relation_supported":"yes","direction_supported":"yes","evidence_supported":"yes"})
            }
            "memory_web_audit_v3" => {
                let candidates = packet["sources"].as_array().unwrap().iter().filter_map(|row| {
                    let text = row["text"].as_str()?;
                    let i = MANAGED_PROJECT.iter().chain(MANAGED_PRIVATE.iter()).position(|&source| source==text)?;
                    Some(json!({"subject":format!("Fixture topic {i}"),"source_slots":[row["slot"]]}))
                }).collect::<Vec<_>>();
                json!({"ego":{"candidates":candidates,"lookups":[]},"perception":{"candidates":[],"lookups":[]}})
            }
            "reliquary_ego_rel_synthesize" => {
                let source = &packet["memories"][0];
                json!({"points":[{"statement":source["text"],"status":"observed","time_scope":"current","support":[{"slot":source["slot"],"quote":source["text"]}]}]})
            }
            "reliquary_ego_rel_verify" => {
                let checks = packet["points"].as_array().unwrap().iter().map(|p|json!({"point_id":p["point_id"],"meaning":"supported","status":"supported","time_scope":"supported","attribution":"supported","hold_reason":""})).collect::<Vec<_>>();
                let mut reply = json!({"checks":checks});
                if let Some(rows) = packet["replacement_candidates"].as_array() {
                    reply["replacement_checks"]=json!(rows.iter().map(|r|json!({"point_id":r["point_id"],"candidate_id":r["candidate_id"],"predecessor_id":r["predecessor_id"],"predecessor_revision":r["predecessor_revision"],"relationship":"independent"})).collect::<Vec<_>>());
                }
                reply
            }
            "ego_phy_draft" => {
                let paragraphs=packet["memories"].as_array().unwrap().iter().filter(|s|s["text"].as_str().is_some_and(|t|MANAGED_PRIVATE.contains(&t))).map(|s|json!({"text":s["text"],"support":[{"slot":s["slot"],"quote":s["text"]}]})).collect::<Vec<_>>();
                json!({"paragraphs":paragraphs})
            }
            "ego_phy_verify" => {
                let checks=packet["final_summary"]["paragraphs"].as_array().unwrap().iter().map(|p| json!({"paragraph_id":p["paragraph_id"],"meaning":"supported","time":"supported","scope":"supported","attribution":"supported","hold_reason":""})).collect::<Vec<_>>();
                json!({"checks":checks,"continuity":supported})
            }
            other => panic!("unexpected managed fixture schema {other}"),
        })
    }
}

#[test]
fn accepted_a_and_b_publish_managed_ego_before_late_a_and_preserve_historical_receipts() {
    fs::create_dir_all(".test-tmp").unwrap();
    let temp = tempfile::tempdir_in(".test-tmp").unwrap();
    let rel_path = temp.path().join("cohort.rel");
    let phy_path = temp.path().join("cohort.phy");
    drop(Rel::create(&rel_path).unwrap());
    drop(crate::Phylactery::create(&phy_path).unwrap());
    let open = || {
        let gateway = Gateway::new();
        let owner = gateway
            .mount_rel(&Rel::open(&rel_path).unwrap(), true)
            .unwrap();
        let phy = gateway
            .mount_phylactery(&crate::Phylactery::open(&phy_path).unwrap(), true)
            .unwrap();
        let token = "managed-cohort-fixture-private-credential-0123456789";
        let (admission, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
            "fixture",
            token,
            [
                OwnerGrant::OperateRel(owner),
                OwnerGrant::ManageRel(owner),
                OwnerGrant::OperatePhylactery(phy),
            ],
        )])
        .install(&gateway)
        .unwrap();
        let instance = admission.authenticate(token).unwrap();
        (gateway, owner, phy, instance)
    };
    let write_source = |name: &str, ids: &[(&str, i64, String)]| {
        let path = temp.path().join(name);
        let conversations = ids
            .iter()
            .map(|(id, _, _)| json!({"id":id,"title":id}))
            .collect::<Vec<_>>();
        let turns=ids.iter().map(|(id,t,text)|json!({"conversation_id":id,"id":id,"role":"user","timestamp_ns":t,"content":text,"branch_id":"main","canonical":true})).collect::<Vec<_>>();
        let branches=ids.iter().map(|(id,_,_)|json!({"conversation_id":id,"id":"main","leaf_node_id":id,"canonical":true})).collect::<Vec<_>>();
        let episodes=ids.iter().map(|(id,_,_)|json!({"conversation_id":id,"start_node_id":id,"end_node_id":id,"turn_count":1})).collect::<Vec<_>>();
        fs::write(&path,json!({"schema":"reliquary-native-live-2day-v1","window_start":"1970-01-01T00:00:01Z","window_end_exclusive":"1970-01-01T00:00:09Z","conversations":conversations,"turns":turns,"branches":branches,"episodes":episodes}).to_string()).unwrap();
        path
    };
    let text = |n: usize| format!("{} {}", MANAGED_PROJECT[n], MANAGED_PRIVATE[n]);
    let a = write_source(
        "a.json",
        &[
            ("accepted-a", 1_000_000_001, text(0)),
            ("accepted-late", 2_000_000_001, text(2)),
            ("held", 3_000_000_001, "never infer held".into()),
        ],
    );
    let b = write_source("b.json", &[("accepted-b", 4_000_000_001, text(1))]);
    let (gateway, owner, phy, instance) = open();
    let a = instance
        .stage_native_import(
            owner,
            NativeImportPlan::from_path(&a, NativeImportFormat::Normalized, None).unwrap(),
        )
        .unwrap();
    drop(instance);
    drop(gateway);
    // Make the deferred/held outcomes durable before the bounded round starts.
    // A 30s deadline excludes the retry from the initial first-round cohort.
    let now = || {
        i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
        )
        .unwrap()
    };
    let due = now() + 30_000_000_000;
    {
        let mut writer = RelWriter::open_path_current(&rel_path).unwrap();
        for id in a.episode_ids.iter().copied().map(EpisodeId) {
            let when = writer.read_session().episode(id).unwrap().source_through_ns;
            if when < 2_000_000_000 {
                continue;
            }
            let time = now();
            let claim = writer
                .claim_native_import_episode(&a.import_id, id, "fixture", time, 120_000_000_000)
                .unwrap();
            if when < 3_000_000_000 {
                writer
                    .defer_insomnia_claim(
                        Some(&a.import_id),
                        &claim,
                        time + 1,
                        due,
                        "insomnia_diagnostic:insomnia_extraction_schema:0".into(),
                        None,
                    )
                    .unwrap();
            } else {
                writer
                    .hold_native_import_claim(
                        &a.import_id,
                        &claim,
                        time + 1,
                        "synthetic held".into(),
                        None,
                    )
                    .unwrap();
            }
        }
    }
    let calls = Arc::new(Mutex::new(Vec::new()));
    let endpoint = Arc::new(ManagedLifecycleEndpoint {
        calls: calls.clone(),
    });
    let runtime = ConfiguredRuntime::hosted(
        endpoint.clone(),
        Arc::new(Embedding),
        HostedInferenceIdentity::new(
            "fixture",
            "fixture",
            "fixture",
            "fixture",
            2,
            HostedEmbeddingInputSemantics::Shared,
            EmbeddingNormalization::L2,
        )
        .unwrap(),
    )
    .unwrap()
    .with_native_perception_decision(
        Arc::new(reliquary_switchboard::GeneralDecisionEndpoint::new(
            endpoint,
        )),
        "managed-fixture",
    )
    .unwrap();
    let lifecycle = ImportLifecycle::new(temp.path())
        .unwrap()
        .with_managed_wait(Duration::from_secs(60))
        .unwrap();
    let plan = ImportLifecyclePlan {
        perception: true,
        ego: true,
    };
    let a_request = ImportLifecycleRequest {
        owner,
        import_id: a.import_id,
        destination: Some(phy),
        plan,
        resume_paused: false,
    };
    let (gateway, _, _, instance) = open();
    let a_status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime,
            &a_request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(
        a_status.disposition,
        ImportLifecycleDisposition::Complete,
        "{a_status:?}"
    );
    let a_receipt = a_status.foreground.unwrap();
    assert!(a_receipt.completed_with_outstanding);
    assert!(a_receipt.ego.iter().all(ManagedOwnerOutcome::is_complete));
    assert!(
        a_receipt
            .perception
            .iter()
            .all(ManagedOwnerOutcome::is_complete)
    );
    let summary = instance
        .inspect_ego_rel_summary(phy, owner, None)
        .unwrap()
        .unwrap();
    assert!(
        summary
            .points
            .iter()
            .any(|p| p.statement.as_deref() == Some(MANAGED_PROJECT[0]))
    );
    assert!(
        instance
            .inspect_ego_phy_summary(phy, None)
            .unwrap()
            .unwrap()
            .text
            .unwrap()
            .text
            .contains(MANAGED_PRIVATE[0])
    );
    let b = instance
        .stage_native_import(
            owner,
            NativeImportPlan::from_path(&b, NativeImportFormat::Normalized, None).unwrap(),
        )
        .unwrap();
    let b_request = ImportLifecycleRequest {
        owner,
        import_id: b.import_id,
        destination: Some(phy),
        plan,
        resume_paused: false,
    };
    let b_status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime,
            &b_request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(
        b_status.disposition,
        ImportLifecycleDisposition::Complete,
        "{b_status:?}"
    );
    let b_receipt = b_status.foreground.unwrap();
    assert!(b_receipt.ego.iter().all(ManagedOwnerOutcome::is_complete));
    assert!(
        instance
            .inspect_ego_rel_summary(phy, owner, None)
            .unwrap()
            .unwrap()
            .points
            .iter()
            .any(|p| p.statement.as_deref() == Some(MANAGED_PROJECT[1]))
    );
    assert!(
        instance
            .inspect_ego_phy_summary(phy, None)
            .unwrap()
            .unwrap()
            .text
            .unwrap()
            .text
            .contains(MANAGED_PRIVATE[1])
    );
    assert_eq!(
        lifecycle
            .status(&instance, &a_request)
            .unwrap()
            .unwrap()
            .foreground,
        Some(a_receipt.clone())
    );
    // A third all-held import on the same owners cannot borrow B's genuinely
    // published audit/Ego proof. No new inference and no revision change.
    let c = write_source(
        "c.json",
        &[("held-c", 5_000_000_001, "never infer held C".into())],
    );
    let c = instance
        .stage_native_import(
            owner,
            NativeImportPlan::from_path(&c, NativeImportFormat::Normalized, None).unwrap(),
        )
        .unwrap();
    let before_c_calls = calls.lock().unwrap().len();
    let before_c_rel = instance
        .inspect_ego_rel_summary(phy, owner, None)
        .unwrap()
        .unwrap()
        .revision;
    let before_c_phy = instance
        .inspect_ego_phy_summary(phy, None)
        .unwrap()
        .unwrap()
        .revision;
    drop(instance);
    drop(gateway);
    {
        let mut writer = RelWriter::open_path_current(&rel_path).unwrap();
        let time = now();
        let claim = writer
            .claim_native_import_episode(
                &c.import_id,
                EpisodeId(c.episode_ids[0]),
                "fixture",
                time,
                120_000_000_000,
            )
            .unwrap();
        writer
            .hold_native_import_claim(
                &c.import_id,
                &claim,
                time + 1,
                "synthetic all held".into(),
                None,
            )
            .unwrap();
    }
    let (gateway, _, _, instance) = open();
    let c_request = ImportLifecycleRequest {
        owner,
        import_id: c.import_id,
        destination: Some(phy),
        plan,
        resume_paused: false,
    };
    let c_status = lifecycle
        .run(
            &gateway,
            &instance,
            &runtime,
            &c_request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(c_status.disposition, ImportLifecycleDisposition::Complete);
    let c_receipt = c_status.foreground.unwrap();
    assert!(c_receipt.completed_with_outstanding);
    assert!(
        c_receipt
            .ego
            .iter()
            .chain(c_receipt.perception.iter())
            .all(|o| o.disposition == ManagedOwnerDisposition::DependencyDeferred)
    );
    assert_eq!(
        calls.lock().unwrap().len(),
        before_c_calls,
        "all-held source reused no inference"
    );
    assert_eq!(
        instance
            .inspect_ego_rel_summary(phy, owner, None)
            .unwrap()
            .unwrap()
            .revision,
        before_c_rel
    );
    assert_eq!(
        instance
            .inspect_ego_phy_summary(phy, None)
            .unwrap()
            .unwrap()
            .revision,
        before_c_phy
    );
    assert_eq!(
        lifecycle
            .status(&instance, &b_request)
            .unwrap()
            .unwrap()
            .foreground,
        Some(b_receipt.clone())
    );
    // No background host is running in this fixture: late work waits until
    // its durable due time, then processes at the current cut exactly once.
    let left = due.saturating_sub(now());
    if left > 0 {
        std::thread::sleep(Duration::from_nanos(left as u64) + Duration::from_millis(100));
    }
    let tail = lifecycle
        .run_background(
            &gateway,
            &instance,
            &runtime,
            &a_request,
            &AtomicBool::new(false),
            |_, _, _| {},
        )
        .unwrap();
    assert_eq!(tail.foreground, Some(a_receipt.clone()));
    assert_eq!(
        instance
            .processing_status(owner, Some(&a_request.import_id))
            .unwrap()
            .complete,
        2
    );
    assert!(
        instance
            .inspect_ego_rel_summary(phy, owner, None)
            .unwrap()
            .unwrap()
            .points
            .iter()
            .any(|p| p.statement.as_deref() == Some(MANAGED_PROJECT[2]))
    );
    assert!(
        instance
            .inspect_ego_phy_summary(phy, None)
            .unwrap()
            .unwrap()
            .text
            .unwrap()
            .text
            .contains(MANAGED_PRIVATE[2])
    );
    drop(instance);
    drop(gateway);
    let (_, _, _, instance) = open();
    assert_eq!(
        lifecycle
            .status(&instance, &a_request)
            .unwrap()
            .unwrap()
            .foreground,
        Some(a_receipt)
    );
    assert_eq!(
        lifecycle
            .status(&instance, &b_request)
            .unwrap()
            .unwrap()
            .foreground,
        Some(b_receipt)
    );
    assert_eq!(
        lifecycle
            .status(&instance, &c_request)
            .unwrap()
            .unwrap()
            .foreground,
        Some(c_receipt)
    );
    assert_eq!(
        calls
            .lock()
            .unwrap()
            .iter()
            .filter(|name| name.as_str() == "insomnia_authority_disposition_ledger")
            .count(),
        3
    );
}
