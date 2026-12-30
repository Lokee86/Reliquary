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
