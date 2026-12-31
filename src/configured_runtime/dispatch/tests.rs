use super::*;
use crate::InferenceContract;
use serde_json::json;

struct Provider;
impl GeneralEndpoint for Provider {
    fn model(&self) -> &str {
        "script"
    }
    fn complete_json(
        &self,
        p: &str,
        user: &str,
        _: &str,
        schema: &Value,
    ) -> Result<Value, Failure> {
        assert_eq!(user, "fixture");
        if p.ends_with("require explicit links") {
            assert!(schema["properties"]["direction_supported"].is_null());
            assert!(
                schema["required"]
                    .as_array()
                    .unwrap()
                    .contains(&json!("direction"))
            );
            return Ok(json!({"relation":"yes","direction":"no","evidence":"uncertain"}));
        }
        Ok(json!({"builtin":true}))
    }
}
impl EmbeddingEndpoint for Provider {
    fn model(&self) -> Option<&str> {
        Some("embed")
    }
    fn dimensions(&self) -> u32 {
        2
    }
    fn normalization(&self) -> EmbeddingNormalization {
        EmbeddingNormalization::L2
    }
    fn embed(&self, _: Mode, inputs: &[String]) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        Ok(vec![vec![1., 0.]; inputs.len()])
    }
}
fn runtime(policy: RuntimePolicy) -> ConfiguredRuntime {
    unbound().with_policy(policy).unwrap()
}
fn unbound() -> ConfiguredRuntime {
    let id = HostedInferenceIdentity::new(
        "host",
        "script",
        "host",
        "embed",
        2,
        HostedEmbeddingInputSemantics::Shared,
        EmbeddingNormalization::L2,
    )
    .unwrap();
    ConfiguredRuntime::hosted(Arc::new(Provider), Arc::new(Provider), id).unwrap()
}
const OWNER: &str = "01010101010101010101010101010101";
fn parse(v: Value) -> RuntimePolicy {
    RuntimePolicy::parse(&serde_json::to_vec(&v).unwrap()).unwrap()
}

#[test]
fn verifier_override_is_scoped_and_does_not_change_classifier() {
    let mut contract = InferenceContract::fork("dream.verify", "links", 2).unwrap();
    contract.instructions_append = "require explicit links".into();
    contract.response_fields = ["relation", "direction", "evidence"]
        .map(|n| (format!("{n}_supported"), n.to_owned()))
        .into();
    let reply = json!({"relation":"yes","direction":"no","evidence":"uncertain"});
    assert_eq!(
        contract.verifier_preview(Some(reply)).unwrap()["verdict"],
        "reject"
    );
    assert!(
        contract
            .verifier_preview(Some(
                json!({"relation":"yes","direction":"no","evidence":"fake"})
            ))
            .is_err()
    );
    let policy = parse(
        json!({"format_version":1,"contracts":[contract],"routes":{"v":"general"},
        "systems":{"dream":{"workers":4}},"owners":{(OWNER):{"systems":{"dream":{"workers":2}},
        "operations":{"dream.verify":{"contract":"links@2","route":"v"}}}}}),
    );
    let r = runtime(policy);
    let background = r.worker_endpoint("dream").unwrap();
    let local = background.for_owner([1; 16]).unwrap();
    assert_eq!(local.parallelism(), Some(2));
    assert_eq!(background.parallelism(), Some(4));
    assert!(local.contract_digest("dream.classify").is_none());
    assert!(local.contract_digest("dream.verify").is_some());
    let call = |e: &Route| {
        e.complete_json(
            "default",
            "fixture",
            "dream_pair_verification",
            &reliquary_dream::dream_verifier_schema(),
        )
        .unwrap()
    };
    assert_eq!(call(&local)["direction_supported"], "no");
    assert_eq!(call(&background)["builtin"], true);
    assert_eq!(r.inference_status()["usage"]["requests"], 2);
}
#[test]
fn host_restrictions_survive_owner_overrides_and_replacement() {
    let mut restrictions = crate::HostRestrictions::default();
    restrictions.limits.inference_in_flight = Some(2);
    restrictions.disabled_systems.insert("dream".to_owned());
    let owner = OWNER.parse().unwrap();
    let policy = parse(
        json!({"format_version":1,"limits":{"inference_in_flight":4,"models":{"script":3}},"owners":{(OWNER):{"systems":{"dream":{"mode":"automatic"}}}}}),
    );
    let r = unbound()
        .with_host_policy(policy.clone(), restrictions)
        .unwrap();
    for binding in [&r, &r.replace_policy(policy).unwrap()] {
        let effective = binding.effective_policy(Some(owner)).unwrap();
        assert_eq!(effective["limits"]["models"]["script"], 2);
        assert_eq!(effective["systems"]["dream"]["mode"], "off");
        assert!(binding.scoped(owner).dream_endpoint().is_none());
    }
}

#[test]
fn management_publication_respects_off_without_blocking_other_owners() {
    let runtime = runtime(parse(
        json!({"format_version":1,"owners":{(OWNER):{"systems":{"relationships":{"mode":"off"}}}}}),
    ));
    let gateway = crate::Gateway::new();
    gateway.set_management_runtime(Some(&runtime));
    assert!(
        gateway
            .check_management_policy(OWNER.parse().unwrap(), "relationships")
            .is_err()
    );
    assert!(
        gateway
            .check_management_policy(OwnerId::from_bytes([2; 16]), "relationships")
            .is_ok()
    );
}

#[test]
fn limits_reject_oversized_embeddings_before_admission() {
    let r = runtime(parse(
        json!({"format_version":1,"operations":{"embedding.query":{"max_input_bytes":3}}}),
    ));
    let endpoint = r.embedding_endpoint().unwrap();
    assert!(endpoint.embed(Mode::Query, &["éé".into()]).is_err());
    assert_eq!(r.inference_status()["usage"]["requests"], 0);
    assert!(endpoint.embed(Mode::Document, &["éé".into()]).is_ok());
}

#[test]
fn manual_admission_cannot_enable_off_owners() {
    let r = runtime(parse(
        json!({"format_version":1,"systems":{"dream":{"mode":"manual"}},
        "owners":{(OWNER):{"systems":{"dream":{"mode":"off"}}}}}),
    ));
    assert!(r.dream_endpoint().is_none());
    let run = r.for_manual_run("dream").unwrap();
    assert!(run.dream_endpoint().is_some());
    assert!(
        run.scoped(OWNER.parse().unwrap())
            .dream_endpoint()
            .is_none()
    );
    assert!(!run.worker_endpoint("dream").unwrap().enabled_for([1; 16]));
    assert!(r.dream_endpoint().is_none());
    assert!(r.for_manual_run("unknown").is_err());
}
#[test]
fn owner_views_share_background_and_per_model_limits_and_request_budget() {
    let r = runtime(parse(
        json!({"format_version":1,"limits":{"inference_in_flight":3,"background_in_flight":2,
        "models":{"shared":1},"max_requests":4,"wait_timeout_ms":2}}),
    ));
    let a = r.scope.as_ref().unwrap();
    let b = a.at([1; 16]);
    let first = a.admit("shared", true).unwrap();
    assert!(b.admit("shared", false).is_err());
    let second = b.admit("other", true).unwrap();
    assert!(a.admit("another", true).is_err());
    let foreground = b.admit("read", false).unwrap();
    assert!(a.admit("extra", false).is_err());
    drop((first, second, foreground));
    assert!(b.admit("shared", true).is_ok());
    assert!(
        r.embedding_endpoint()
            .unwrap()
            .embed(Mode::Query, &["x".into()])
            .is_err()
    );
    let usage = &r.inference_status()["usage"];
    assert_eq!(usage["peak"], 3);
    assert_eq!(usage["active"], 0);
    assert_eq!(usage["requests"], 4);
    assert_eq!(usage["rejected"], 4);
}
#[test]
fn replace_during_call_rejects_old_answers_and_preserves_usage() {
    use std::sync::Barrier;
    struct Blocked(Barrier);
    impl GeneralEndpoint for Blocked {
        fn model(&self) -> &str {
            "script"
        }
        fn complete_json(&self, _: &str, _: &str, _: &str, _: &Value) -> Result<Value, Failure> {
            self.0.wait();
            self.0.wait();
            Ok(json!({"stale":true}))
        }
    }
    let provider = Arc::new(Blocked(Barrier::new(2)));
    let id = HostedInferenceIdentity::new(
        "host",
        "script",
        "host",
        "embed",
        2,
        HostedEmbeddingInputSemantics::Shared,
        EmbeddingNormalization::L2,
    )
    .unwrap();
    let runtime = ConfiguredRuntime::hosted(provider.clone(), Arc::new(Provider), id)
        .unwrap()
        .with_policy(RuntimePolicy::default())
        .unwrap();
    let endpoint = runtime.dream_endpoint().unwrap();
    let old = endpoint.clone();
    let request = std::thread::spawn(move || {
        old.complete_json("", "", "dream_pair_verification", &Value::Null)
    });
    provider.0.wait();
    let next=runtime.replace_policy(parse(json!({"format_version":1,"limits":{"max_requests":1},"systems":{"dream":{"mode":"off"}}}))).unwrap();
    provider.0.wait();
    assert!(request.join().unwrap().is_err());
    assert!(next.dream_endpoint().is_none());
    assert!(
        endpoint
            .complete_json("", "", "dream_pair_verification", &Value::Null)
            .is_err()
    );
    assert!(runtime.replace_policy(RuntimePolicy::default()).is_err());
    assert_eq!(next.inference_status()["usage"]["active"], 0);
    assert_eq!(next.inference_status()["usage"]["requests"], 1);
    assert!(
        next.embedding_endpoint()
            .unwrap()
            .embed(Mode::Query, &["x".into()])
            .is_err()
    );
}

#[test]
fn invalid_and_ambiguous_inputs_are_rejected() {
    for s in [
        r#"{"format_version":2}"#,
        r#"{"format_version":1,"opaque":true}"#,
        r#"{"format_version":1,"systems":{"dream":{},"dream":{}}}"#,
        r#"{"format_version":1,"systems":{"dream":{"workers":0}}}"#,
        r#"{"format_version":1,"systems":{"ego":{"workers":2}}}"#,
        r#"{"format_version":1,"operations":{"dream.verify":{"contract":"missing"}}}"#,
        r#"{"format_version":1,"archive":{"turns":2,"overlap":2}}"#,
        r#"{"format_version":1,"owners":{"user/path":{}}}"#,
        r#"{"format_version":1,"limits":{"inference_in_flight":1,"background_in_flight":2}}"#,
    ] {
        assert!(RuntimePolicy::parse(s.as_bytes()).is_err(), "{s}")
    }
}

#[test]
fn preview_apply_retry_reopen_stale_writer_and_rollback() {
    let tmp = tempfile::tempdir().unwrap();
    let path = tmp.path().join("test.cfg");
    let mut cfg = ReliquaryConfig::new_blank(&path);
    let policy = parse(json!({"format_version":1,"systems":{"dream":{"workers":2}}}));
    let report = cfg.preview_policy(&policy, None).unwrap();
    assert!(!path.exists());
    assert_eq!(
        report["after"]["systems"]["dream"]["workers_origin"],
        "profile"
    );
    let digest = policy.digest();
    assert!(cfg.apply_policy(policy.clone(), 0, "wrong", "r1").is_err());
    assert!(!path.exists());
    let first = cfg.apply_policy(policy.clone(), 0, &digest, "r1").unwrap();
    let bytes = std::fs::read(&path).unwrap();
    assert_eq!(bytes[10], 1);
    assert_eq!(
        cfg.apply_policy(policy.clone(), 0, &digest, "r1")
            .unwrap()
            .revision,
        first.revision
    );
    let mut stale = ReliquaryConfig::inspect(&path).unwrap();
    assert_eq!(stale.policy().digest(), digest);
    assert_eq!(bytes, std::fs::read(&path).unwrap());
    assert!(cfg.apply_policy(policy.clone(), 0, &digest, "r2").is_err());
    let original = RuntimePolicy::default().digest();
    cfg.rollback_policy(0, 1, &original, "undo").unwrap();
    assert!(stale.apply_policy(policy, 1, &digest, "competing").is_err());
    let reopened = ReliquaryConfig::open(&path).unwrap();
    assert_eq!(reopened.policy_revision(), 2);
    assert_eq!(reopened.policy().digest(), original);
    assert_eq!(reopened.policy_history()[1].restored, Some(0));
    let mut downgraded = bytes;
    downgraded[10] = 0;
    std::fs::write(&path, downgraded).unwrap();
    assert!(ReliquaryConfig::inspect(path).is_err());
}

#[test]
fn entity_stage_worker_counts_are_scoped_and_bounded() {
    let base = runtime(RuntimePolicy::default());
    assert_eq!(base.entity_stage_workers("entity_extraction"), 1);
    assert_eq!(base.entity_stage_workers("entity_resolution"), 1);
    assert!(base.entity_fast_decision_endpoint().is_none());
    let r = runtime(parse(json!({
        "format_version":1,
        "systems":{"entity_extraction":{"workers":16},"entity_resolution":{"workers":12}},
        "owners":{(OWNER):{"systems":{"entity_extraction":{"workers":4},
            "entity_resolution":{"mode":"off","workers":2}}}}
    })));
    let owner: OwnerId = OWNER.parse().unwrap();
    let scoped = r.scoped(owner);
    assert_eq!(
        r.entity_extraction_endpoint().unwrap().parallelism(),
        Some(16)
    );
    assert_eq!(r.entity_stage_workers("entity_resolution"), 12);
    assert_eq!(
        scoped.entity_extraction_endpoint().unwrap().parallelism(),
        Some(4)
    );
    assert_eq!(scoped.entity_stage_workers("entity_resolution"), 2);
    assert!(scoped.entity_endpoint().is_none());
    assert_eq!(
        r.effective_policy(Some(owner)).unwrap()["systems"]["entity_resolution"]["workers_origin"],
        "owner"
    );
    for (system, workers) in [
        ("entity_extraction", 0),
        ("entity_resolution", 17),
        ("dream", 9),
    ] {
        let text = json!({"format_version":1,"systems":{(system):{"workers":workers}}});
        assert!(RuntimePolicy::parse(&serde_json::to_vec(&text).unwrap()).is_err());
    }
}

#[test]
fn entity_decision_and_extraction_share_capacity_without_sharing_a_model_key() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    struct Fast(AtomicUsize);
    impl DecisionEndpoint for Fast {
        fn model(&self) -> &str {
            "fast"
        }
        fn evaluate(&self, _: &Value, _: &Value) -> Result<Value, DecisionEndpointError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(json!({"fixture":true}))
        }
    }
    let r = runtime(parse(json!({"format_version":1,
        "limits":{"inference_in_flight":2,"background_in_flight":2,"models":{"fast":1,"script":1},"wait_timeout_ms":2},
        "systems":{"entity_resolution":{"mode":"manual"}},
        "owners":{(OWNER):{"systems":{"entity_resolution":{"mode":"off"}}}}
    })));
    let provider = Arc::new(Fast(AtomicUsize::new(0)));
    let disabled = r.decision(provider.clone(), DecisionConsumer::EntityResolution);
    assert!(disabled.evaluate(&json!({}), &json!({})).is_err());
    let r = r.for_manual_run("entity_resolution").unwrap();
    let decision = r.decision(provider.clone(), DecisionConsumer::EntityResolution);
    let off = decision
        .for_owner(OWNER.parse::<OwnerId>().unwrap().as_bytes())
        .unwrap();
    assert!(off.evaluate(&json!({}), &json!({})).is_err());
    let scope = r.scope.as_ref().unwrap();
    let extraction = scope.admit("script", true).unwrap();
    assert!(decision.evaluate(&json!({}), &json!({})).is_ok());
    let fast = scope.admit("fast", true).unwrap();
    assert!(decision.evaluate(&json!({}), &json!({})).is_err());
    assert!(scope.admit("other", true).is_err());
    drop(extraction);
    assert!(decision.evaluate(&json!({}), &json!({})).is_err());
    drop(fast);
    assert!(decision.evaluate(&json!({}), &json!({})).is_ok());
    assert_eq!(provider.0.load(Ordering::Relaxed), 2);
    assert_eq!(r.inference_status()["usage"]["peak"], 2);
}

#[test]
fn entity_capacity_expiry_is_a_local_defer_not_a_provider_attempt() {
    use std::sync::{
        Mutex,
        atomic::{AtomicUsize, Ordering},
        mpsc,
    };
    struct Blocked {
        entered: mpsc::Sender<()>,
        release: Mutex<mpsc::Receiver<()>>,
        calls: AtomicUsize,
    }
    impl GeneralEndpoint for Blocked {
        fn model(&self) -> &str {
            "script"
        }
        fn complete_json(&self, _: &str, _: &str, _: &str, _: &Value) -> Result<Value, Failure> {
            self.calls.fetch_add(1, Ordering::Relaxed);
            self.entered.send(()).unwrap();
            self.release
                .lock()
                .unwrap()
                .recv_timeout(Duration::from_secs(5))
                .unwrap();
            Ok(json!({"builtin":true}))
        }
    }
    struct Fast(AtomicUsize);
    impl DecisionEndpoint for Fast {
        fn model(&self) -> &str {
            "fast"
        }
        fn evaluate(&self, _: &Value, _: &Value) -> Result<Value, DecisionEndpointError> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(json!({"fixture":true}))
        }
    }
    let (entered, wait_entered) = mpsc::channel();
    let (release, wait_release) = mpsc::channel();
    let provider = Arc::new(Blocked {
        entered,
        release: Mutex::new(wait_release),
        calls: AtomicUsize::new(0),
    });
    let identity = HostedInferenceIdentity::new(
        "host",
        "script",
        "host",
        "embed",
        2,
        HostedEmbeddingInputSemantics::Shared,
        EmbeddingNormalization::L2,
    )
    .unwrap();
    let runtime = ConfiguredRuntime::hosted(provider.clone(), Arc::new(Provider), identity)
        .unwrap()
        .with_policy(parse(json!({"format_version":1,
            "limits":{"inference_in_flight":1,"background_in_flight":1,"wait_timeout_ms":5,
                "max_requests":2}
        })))
        .unwrap();
    let general = runtime.entity_extraction_endpoint().unwrap();
    let fast = Arc::new(Fast(AtomicUsize::new(0)));
    let decision = runtime.decision(fast.clone(), DecisionConsumer::EntityResolution);
    std::thread::scope(|scope| {
        let holder = scope.spawn(|| {
            general.complete_json(
                "p",
                "fixture",
                "insomnia_memory_entity_mentions",
                &json!({}),
            )
        });
        wait_entered.recv_timeout(Duration::from_secs(5)).unwrap();
        let second = general.complete_json(
            "p",
            "fixture",
            "insomnia_memory_entity_mentions",
            &json!({}),
        );
        let other = decision.evaluate(&json!({}), &json!({}));
        let rejected = runtime.inference_status();
        // Release before assertions to guarantee completion even on mismatch.
        release.send(()).unwrap();
        assert!(holder.join().unwrap().is_ok());
        assert!(matches!(second, Err(Failure::LocalCapacityTimeout)));
        assert!(matches!(
            other,
            Err(DecisionEndpointError::LocalCapacityTimeout)
        ));
        assert_eq!(rejected["usage"]["requests"], 1);
        assert_eq!(rejected["usage"]["active"], 1);
        assert_eq!(rejected["usage"]["rejected"], 2);
        assert_eq!(provider.calls.load(Ordering::Relaxed), 1);
        assert_eq!(fast.0.load(Ordering::Relaxed), 0);
    });
    assert!(decision.evaluate(&json!({}), &json!({})).is_ok());
    assert_eq!(fast.0.load(Ordering::Relaxed), 1);
    assert!(matches!(
        decision.evaluate(&json!({}), &json!({})),
        Err(DecisionEndpointError::InvalidConfiguration(
            "runtime request budget exhausted"
        ))
    ));
}

struct PrivacyRecorder {
    host: Option<&'static str>,
    seen: std::sync::Mutex<Vec<Value>>,
}
impl GeneralEndpoint for PrivacyRecorder {
    fn recipient_host(&self) -> Option<&str> {
        self.host
    }
    fn model(&self) -> &str {
        "script"
    }
    fn complete_json(
        &self,
        prompt: &str,
        input: &str,
        _: &str,
        schema: &Value,
    ) -> Result<Value, Failure> {
        let value = serde_json::from_str::<Value>(input).unwrap();
        self.seen
            .lock()
            .unwrap()
            .push(json!([prompt, value, schema]));
        Ok(value)
    }
    fn complete_json_with_tool(
        &self,
        prompt: &str,
        input: &str,
        _: &str,
        schema: &Value,
        tool: GeneralTool<'_>,
        run: &mut dyn FnMut(Value) -> Result<Value, Failure>,
    ) -> Result<Value, Failure> {
        let input: Value = serde_json::from_str(input).unwrap();
        let result = run(input.clone())?;
        self.seen
            .lock()
            .unwrap()
            .push(json!([prompt, input, schema, tool.schema, result]));
        Ok(result)
    }
}
impl DecisionEndpoint for PrivacyRecorder {
    fn recipient_host(&self) -> Option<&str> {
        self.host
    }
    fn model(&self) -> &str {
        "decision"
    }
    fn evaluate(&self, state: &Value, questions: &Value) -> Result<Value, DecisionEndpointError> {
        self.seen.lock().unwrap().push(json!([state, questions]));
        Ok(state.clone())
    }
}
impl EmbeddingEndpoint for PrivacyRecorder {
    fn recipient_host(&self) -> Option<&str> {
        self.host
    }
    fn model(&self) -> Option<&str> {
        Some("embed")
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
        mode: Mode,
        inputs: &[String],
        _: usize,
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        self.embed(mode, inputs)
    }
    fn embed(&self, _: Mode, inputs: &[String]) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        self.seen.lock().unwrap().push(json!(inputs));
        Ok(vec![vec![1., 0.]; inputs.len()])
    }
}
fn recorder(host: Option<&'static str>) -> Arc<PrivacyRecorder> {
    Arc::new(PrivacyRecorder {
        host,
        seen: Default::default(),
    })
}
#[test]
fn redaction_global_policy_covers_all_general_systems_and_preserves_input() {
    let r = runtime(parse(
        json!({"format_version":1,"redaction":{"credentials":true,"pii":true},"systems":{"relationships":{"mode":"manual"}}}),
    ));
    let r = r.for_manual_run("relationships").unwrap();
    let target = recorder(Some("api.example.test"));
    let payload = json!({"contact":"alice@example.test","password":"sample-secret-value", "context":"password=sample-secret-value"});
    let input = payload.to_string();
    for &system in crate::configuration::policy::SYSTEMS {
        let endpoint = r.general(Some(target.clone()), system).unwrap();
        assert_eq!(
            endpoint
                .complete_json("fixture", &input, "unknown_schema", &json!({}))
                .unwrap(),
            payload,
            "system {system}"
        );
    }
    let seen = target.seen.lock().unwrap();
    assert_eq!(seen.len(), crate::configuration::policy::SYSTEMS.len());
    for request in seen.iter() {
        assert!(!request.to_string().contains("alice@example.test"));
        assert!(!request.to_string().contains("sample-secret-value"));
    }
}
#[test]
fn redaction_system_and_provider_filters_cover_decisions_and_tool_results() {
    let r = runtime(parse(
        json!({"format_version":1,"systems":{"entity_resolution":{"redaction":{"pii":true,"include_providers":["api.example.test"], "exclude_providers":["private.example.test"]}},"memory_context":{"redaction":{"credentials":true,"pii":true}}}}),
    ));
    let state = json!({"title":"Contact","candidates":[{"email":"alice@example.test"}]});
    let questions = json!({"data":"alice@example.test"});
    let included = recorder(Some("api.example.test"));
    let excluded = recorder(Some("private.example.test"));
    let unknown = recorder(None);
    for (target, redacted) in [(&included, true), (&excluded, false), (&unknown, true)] {
        let decision = r.decision(target.clone(), DecisionConsumer::EntityResolution);
        assert_eq!(decision.evaluate(&state, &questions).unwrap(), state);
        assert_eq!(
            !target.seen.lock().unwrap()[0]
                .to_string()
                .contains("alice@example.test"),
            redacted
        );
    }
    let tool_target = recorder(Some("api.example.test"));
    let endpoint = r
        .general(Some(tool_target.clone()), "memory_context")
        .unwrap();
    let input = json!({"user":"alice@example.test"});
    let result = json!({"credential":"sample-secret-value","note":"password=sample-secret-value"});
    let mut run = |args| {
        assert_eq!(args, input);
        Ok(result.clone())
    };
    let schema = json!({});
    let tool = GeneralTool {
        name: "lookup",
        schema: &schema,
        max_results: 1,
        max_input_bytes: 8000,
    };
    let received = endpoint
        .complete_json_with_tool(
            "fixture",
            &input.to_string(),
            "fixture",
            &schema,
            tool,
            &mut run,
        )
        .unwrap();
    assert_eq!(received, result);
    let sent = tool_target.seen.lock().unwrap()[0].to_string();
    assert!(!sent.contains("alice@example.test"));
    assert!(!sent.contains("sample-secret-value"));
}
#[test]
fn redaction_embedding_versions_prevent_silent_profile_mixing() {
    let r = runtime(parse(
        json!({"format_version":1,"systems":{"vectors":{"redaction":{"credentials":true,"pii":true}}}}),
    ));
    let target = recorder(Some("api.example.test"));
    let protected = r.embeddings(target.clone());
    assert_eq!(protected.input_privacy_policy(), 3);
    let values = [
        "alice@example.test".into(),
        "password=sample-secret-value".into(),
        "Unlabelled sample-secret-value copied here".into(),
    ];
    protected
        .embed_bounded(Mode::Document, &values, 100)
        .unwrap();
    assert_eq!(
        target.seen.lock().unwrap()[0],
        json!([
            "[EMAIL]",
            "password=[SECRET]",
            "Unlabelled [SECRET] copied here"
        ])
    );
    let ordinary = reliquary_vectors::SwitchboardEmbeddingEndpoint::new(target.clone());
    let redacted = reliquary_vectors::SwitchboardEmbeddingEndpoint::new(protected);
    let p1 = reliquary_vectors::profile_from_endpoint(&ordinary).unwrap();
    let p2 = reliquary_vectors::profile_from_endpoint(&redacted).unwrap();
    assert_ne!(p1.id, p2.id);
    assert!(!reliquary_vectors::compare_profiles(&p1, &p2).compatible);
}

#[test]
fn redaction_archive_policy_is_independent_of_memory_vectors() {
    let r = runtime(parse(json!({"format_version":1,
        "systems":{"vectors":{"redaction":{"pii":true}},"archive":{"redaction":{"credentials":true,"include_providers":["api.example.test"]}}}
    })));
    let target = recorder(Some("api.example.test"));
    let endpoint = r.embeddings(target.clone());
    let adapter = reliquary_vectors::SwitchboardEmbeddingEndpoint::new(endpoint.clone());
    let profile = reliquary_vectors::profile_from_endpoint(&adapter).unwrap();
    assert_eq!(profile.archive_redaction_flags(), 1);
    assert_eq!(endpoint.input_privacy_policy(), 10);
    let source = "Contact alice@example.test, password=fictional-secret";
    let prepared =
        reliquary_archive::redact_embedding_text_with_policy(source, true, false).into_owned();
    endpoint
        .embed_archive_bounded(Mode::Document, &[prepared], 100)
        .unwrap();
    let seen = target.seen.lock().unwrap();
    let archive = seen.last().unwrap().to_string();
    assert!(archive.contains("alice@example.test"));
    assert!(!archive.contains("fictional-secret"));
}

#[test]
fn redaction_provider_overrides_and_router_union_preserve_stage_precedence() {
    let policy = parse(
        json!({"format_version":1,"redaction":{"credentials":true,"provider_overrides":{"remote.example.test":{"pii":true}}},
        "systems":{"entity_resolution":{"redaction":{"credentials":false,"pii":false,"include_providers":["remote.example.test","other.example.test","excluded.example.test"],
        "exclude_providers":["excluded.example.test"],"provider_overrides":{"remote.example.test":{"pii":true},"other.example.test":{"credentials":true},"excluded.example.test":{"credentials":true,"pii":true}}}}}}),
    );
    let r = runtime(policy);
    let payload = json!({"contact":"alice@example.test","password":"fictional-secret","note":"password=fictional-secret"});
    for (host, pii, credentials) in [
        (Some("remote.example.test"), true, false),
        (Some("other.example.test"), false, true),
        (Some("excluded.example.test"), false, false),
        (Some("openrouter.ai"), true, true),
        (Some("openrouter.ai."), true, true),
        (Some("remote.example.test."), true, false),
        (None, true, true),
    ] {
        let target = recorder(host);
        let endpoint = r
            .general(Some(target.clone()), "entity_resolution")
            .unwrap();
        assert_eq!(
            endpoint
                .complete_json("fixture", &payload.to_string(), "fixture", &json!({}))
                .unwrap(),
            payload
        );
        let sent = target.seen.lock().unwrap()[0].to_string();
        assert_eq!(!sent.contains("alice@example.test"), pii);
        assert_eq!(!sent.contains("fictional-secret"), credentials);
    }
    let report = r.effective_policy(None).unwrap();
    assert_eq!(
        report["systems"]["entity_resolution"]["redaction_origin"],
        "system"
    );
    assert_eq!(
        report["systems"]["dream"]["redaction_origin"],
        "all_systems"
    );
}

#[test]
fn redaction_expanded_embedding_bytes_are_capped_before_provider_admission() {
    let r = runtime(parse(
        json!({"format_version":1,"systems":{"vectors":{"redaction":{"pii":true}}},
        "operations":{"embedding.query":{"max_input_bytes":6}}}),
    ));
    let target = recorder(Some("api.example.test"));
    let endpoint = r.embeddings(target.clone());
    let inputs = ["a@b.co".to_owned()];
    assert!(endpoint.embed(Mode::Query, &inputs).is_err());
    assert!(endpoint.embed_bounded(Mode::Query, &inputs, 100).is_err());
    assert!(target.seen.lock().unwrap().is_empty());
    assert_eq!(r.inference_status()["usage"]["requests"], 0);
}

#[test]
fn redaction_provider_schema_agrees_with_policy_and_retains_owner_entity_limits() {
    let schema = RuntimePolicy::schema();
    let host_pattern = &schema["properties"]["redaction"]["anyOf"][0]["properties"]["include_providers"]
        ["items"]["pattern"];
    assert_eq!(host_pattern, "^[a-z0-9.:-]{0,252}[a-z0-9:-]$");
    let invalid = json!({"format_version":1,"redaction":{"include_providers":["host.example."]}});
    assert!(RuntimePolicy::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
    let valid = json!({"format_version":1,"redaction":{"include_providers":["host.example"]},"owners":{(OWNER):{"systems":{"entity_resolution":{"workers":16}}}}});
    assert!(RuntimePolicy::parse(&serde_json::to_vec(&valid).unwrap()).is_ok());
    assert_eq!(
        schema["$defs"]["owner_entity_system"]["properties"]["workers"]["maximum"],
        16
    );
    assert!(
        schema["$defs"]["owner_entity_system"]["properties"]
            .get("redaction")
            .is_none()
    );
}

#[test]
fn redaction_rejects_oversized_original_embedding_before_admission() {
    let r = runtime(parse(
        json!({"format_version":1,"systems":{"vectors":{"redaction":{"pii":true}}},
        "operations":{"embedding.query":{"max_input_bytes":12}}}),
    ));
    let target = recorder(Some("api.example.test"));
    let endpoint = r.embeddings(target.clone());
    // This would shrink under redaction; the original source cap must still apply.
    let inputs = ["very.long.address@example.test".to_owned()];
    assert!(endpoint.embed(Mode::Query, &inputs).is_err());
    assert!(endpoint.embed_bounded(Mode::Query, &inputs, 100).is_err());
    assert!(target.seen.lock().unwrap().is_empty());
    assert_eq!(r.inference_status()["usage"]["requests"], 0);
}

#[test]
fn ego_rejection_digest_changes_with_byte_limit_without_changing_accepted_contract() {
    let bind = |limit| {
        runtime(parse(json!({
            "format_version":1,
            "owners":{(OWNER):{"operations":{"ego.rel_verify":{"max_output_bytes":limit}}}}
        })))
        .worker_endpoint("ego")
        .unwrap()
        .for_owner([1; 16])
        .unwrap()
    };
    let first = bind(4096);
    let corrected = bind(8192);
    assert_eq!(
        first.contract_digest("ego.rel_verify"),
        corrected.contract_digest("ego.rel_verify")
    );
    assert_ne!(
        first.rejection_digest("ego.rel_verify"),
        corrected.rejection_digest("ego.rel_verify")
    );
}

#[test]
fn hard_entity_refusal_stops_waiting_sibling_before_provider_call() {
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };
    struct Refuse {
        calls: AtomicUsize,
        entered: Barrier,
        release: Barrier,
    }
    impl GeneralEndpoint for Refuse {
        fn model(&self) -> &str {
            "script"
        }
        fn complete_json(&self, _: &str, _: &str, _: &str, _: &Value) -> Result<Value, Failure> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            self.entered.wait();
            self.release.wait();
            Err(Failure::HttpStatus(403))
        }
    }
    let endpoint = Arc::new(Refuse {
        calls: AtomicUsize::new(0),
        entered: Barrier::new(2),
        release: Barrier::new(2),
    });
    let id = HostedInferenceIdentity::new(
        "host",
        "script",
        "host",
        "embed",
        2,
        HostedEmbeddingInputSemantics::Shared,
        EmbeddingNormalization::L2,
    )
    .unwrap();
    let r = ConfiguredRuntime::hosted(endpoint.clone(), Arc::new(Provider), id)
        .unwrap()
        .with_policy(parse(
            json!({"format_version":1, "limits":{"inference_in_flight":1}}),
        ))
        .unwrap();
    let route = r.worker_endpoint("entity_resolution").unwrap();
    let wave = reliquary_switchboard::ProviderWave::default();
    std::thread::scope(|scope| {
        let first =
            scope.spawn(|| wave.enter(|| route.complete_json("p", "i", "synthetic", &Value::Null)));
        endpoint.entered.wait();
        let second =
            scope.spawn(|| wave.enter(|| route.complete_json("p", "i", "synthetic", &Value::Null)));
        endpoint.release.wait();
        assert!(matches!(
            first.join().unwrap(),
            Err(Failure::HttpStatus(403))
        ));
        assert!(matches!(
            second.join().unwrap(),
            Err(Failure::LocalCapacityTimeout)
        ));
    });
    assert_eq!(endpoint.calls.load(Ordering::SeqCst), 1);
    assert!(!reliquary_switchboard::ProviderWave::stopped());
}

#[test]
fn ego_embedding_memory_privacy_is_profile_scoped_and_ignores_archive_flags() {
    // Owner binding must not weaken the configured profile/system redaction.
    let bind = |archive_pii| {
        runtime(parse(json!({"format_version":1,
            "systems": {
                "vectors":{"redaction":{"pii":true}},
                "archive":{"redaction":{"credentials":false,"pii":archive_pii}}
            }
        })))
    };
    let r = bind(false);
    let endpoint = r.embedding_endpoint().unwrap();
    assert_eq!(endpoint.memory_input_privacy_policy(), 2);
    assert_eq!(
        endpoint
            .for_owner([1; 16])
            .unwrap()
            .memory_input_privacy_policy(),
        2
    );
    assert_eq!(
        endpoint
            .for_owner([2; 16])
            .unwrap()
            .memory_input_privacy_policy(),
        2
    );
    let changed_archive = bind(true).embedding_endpoint().unwrap();
    assert_eq!(
        endpoint.memory_input_privacy_policy(),
        changed_archive.memory_input_privacy_policy()
    );
    assert_ne!(
        endpoint.input_privacy_policy(),
        changed_archive.input_privacy_policy()
    );
    let invalid = json!({"format_version":1,
        "systems":{"vectors":{"redaction":{"pii":true}}},
        "owners":{(OWNER):{"systems":{"vectors":{"redaction":{"pii":false}}}}}
    });
    assert!(RuntimePolicy::parse(&serde_json::to_vec(&invalid).unwrap()).is_err());
}

#[test]
fn ego_rejection_digest_changes_with_effective_redaction() {
    let bind = |pii| {
        runtime(parse(json!({"format_version":1,
            "systems":{"ego":{"redaction":{"pii":pii}}}
        })))
        .worker_endpoint("ego")
        .unwrap()
        .for_owner([1; 16])
        .unwrap()
    };
    let clear = bind(false);
    let corrected = bind(true);
    assert_eq!(
        clear.contract_digest("ego.rel_verify"),
        corrected.contract_digest("ego.rel_verify")
    );
    assert_ne!(
        clear.rejection_digest("ego.rel_verify"),
        corrected.rejection_digest("ego.rel_verify")
    );
}
