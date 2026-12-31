//! Configured CLI acceptance through the command dispatcher and loopback HTTP.

use reliquary_memory::{
    ProductError, ReliquaryConfig,
    test_support::{MockMasterKeyStore, mock_master_key_store},
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    path::PathBuf,
    sync::{
        Arc, Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
    thread,
    time::Duration,
};

const CREDENTIAL: &str = "RELIQUARY_OPERATIONAL_FIXTURE_KEY";
const KEY: &str = "synthetic-operational-cli-test-key";
const PROJECT: &str = "Lantern release uses the amber checklist.";
const LIVE_FOLLOWUP: &str = "Lantern release reviews the checklist before tagging.";
const PRIVATE: &str = "My preferred meeting window is afternoons.";
const QUERY: &str = "Lantern amber checklist";
const REFINEMENT: &str = "Focus on the release";
const REWRITTEN: &str = "Lantern release amber checklist";

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProcessingFault {
    None,
    RecoverableReplies,
    Backpressure,
    EntityBlocked,
    SlowInsomnia,
    ProbeUnavailable,
}

struct Provider {
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    requests: Arc<AtomicUsize>,
    calls: Arc<Mutex<Vec<String>>>,
    worker: Option<thread::JoinHandle<()>>,
}

impl Provider {
    fn with_fault(fault: ProcessingFault) -> Self {
        Self::with_limit(fault, 64)
    }

    fn with_limit(fault: ProcessingFault, max_calls: usize) -> Self {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let addr = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let stop = Arc::new(AtomicBool::new(false));
        let requests = Arc::new(AtomicUsize::new(0));
        let calls = Arc::new(Mutex::new(Vec::new()));
        let shutdown = stop.clone();
        let count = requests.clone();
        let recorded = calls.clone();
        let worker = thread::spawn(move || {
            while !shutdown.load(Ordering::Acquire) {
                match listener.accept() {
                    Ok((stream, _)) => {
                        assert!(
                            count.fetch_add(1, Ordering::Relaxed) < max_calls,
                            "provider call limit"
                        );
                        serve(stream, &recorded, fault);
                    }
                    Err(error) if error.kind() == io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(5));
                    }
                    Err(error) => panic!("accepting fixture connection: {error}"),
                }
            }
        });
        Self {
            addr,
            stop,
            requests,
            calls,
            worker: Some(worker),
        }
    }
}

impl Drop for Provider {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let result = self.worker.take().unwrap().join();
        if !thread::panicking() {
            result.expect("loopback provider failed");
        }
    }
}

fn serve(mut stream: TcpStream, calls: &Mutex<Vec<String>>, fault: ProcessingFault) {
    const MAX_REQUEST: u64 = 256 * 1024;
    let timeout = Some(Duration::from_secs(5));
    stream.set_nonblocking(false).unwrap();
    stream.set_read_timeout(timeout).unwrap();
    stream.set_write_timeout(timeout).unwrap();
    let mut reader = BufReader::new(&stream).take(MAX_REQUEST);
    let mut line = String::new();
    reader.read_line(&mut line).unwrap();
    assert!(line.starts_with("POST / HTTP/1.1"));
    let mut length = None;
    let mut authorized = false;
    loop {
        line.clear();
        assert_ne!(
            reader.read_line(&mut line).unwrap(),
            0,
            "incomplete HTTP headers"
        );
        if line == "\r\n" {
            break;
        }
        if let Some((name, value)) = line.split_once(':') {
            if name.eq_ignore_ascii_case("content-length") {
                length = Some(value.trim().parse::<u64>().unwrap());
            } else if name.eq_ignore_ascii_case("authorization") {
                authorized = value.trim().strip_prefix("Bearer ") == Some(KEY);
            }
        }
    }
    assert!(authorized, "expected the synthetic subprocess credential");
    let length = length.unwrap();
    assert!(
        length <= reader.limit(),
        "provider request exceeds fixture bound"
    );
    let mut body = vec![0; length as usize];
    reader.read_exact(&mut body).unwrap();
    let request: Value = serde_json::from_slice(&body).unwrap();
    let schema = request["response_format"]["json_schema"]["name"]
        .as_str()
        .unwrap_or_else(|| {
            if request["input"].as_array().is_some_and(|inputs| {
                inputs.iter().any(|input| {
                    input
                        .as_str()
                        .is_some_and(|text| text.contains(PROJECT) || text.contains(PRIVATE))
                })
            }) {
                "embedding_imported_memory"
            } else {
                "embedding_or_decision"
            }
        });
    let first = {
        let mut calls = calls.lock().unwrap();
        let first = !calls.iter().any(|call| call == schema);
        calls.push(schema.to_owned());
        first
    };
    if fault == ProcessingFault::SlowInsomnia
        && schema == "insomnia_authority_disposition_ledger"
        && first
    {
        thread::sleep(Duration::from_millis(2200));
    }
    let response = match (fault, schema, first) {
        (ProcessingFault::ProbeUnavailable, "readiness_probe", _) => "404 Not Found",
        (ProcessingFault::RecoverableReplies, "insomnia_memory_entity_mentions", true) => {
            "503 Service Unavailable"
        }
        (ProcessingFault::Backpressure, "insomnia_authority_disposition_ledger", true) => {
            "429 Too Many Requests"
        }
        (ProcessingFault::EntityBlocked, "entity_resolution", true) => "403 Forbidden",
        _ => "200 OK",
    };
    let body = if response == "200 OK" {
        provider_reply(&request, fault).to_string()
    } else if response == "403 Forbidden" {
        json!({"error":{"code":"UNTRUSTED_FIXTURE_SENTINEL","message":"UNTRUSTED_FIXTURE_SENTINEL"}}).to_string()
    } else {
        "{}".to_owned()
    };
    write!(
        stream,
        "HTTP/1.1 {response}\r\nContent-Type: application/json\r\nx-request-id: req_UNTRUSTED_FIXTURE_SENTINEL\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    ).unwrap();
}

fn provider_reply(request: &Value, fault: ProcessingFault) -> Value {
    if let Some(inputs) = request["input"].as_array() {
        assert_eq!(request["dimensions"], 2);
        let data: Vec<_> = (0..inputs.len())
            .map(|index| json!({"index":index,"embedding":[1.0,0.0]}))
            .collect();
        return json!({"data":data});
    }
    if let Some(state) = request.get("state") {
        if request["questions"]["resolution"]["criteria"]["unresolved"].is_string() {
            // Existing named mention on the second import exercises the real
            // Decision fast path. This nonterminal answer leaves the separate
            // General resolver authoritative, as in the production contract.
            return json!({"answers":{"resolution":{"type":"choice","choice":"unresolved",
                "probabilities":{"unresolved":1.0}}}});
        }
        return decision_reply(state);
    }

    let clause = |category, kind, text| {
        json!({
            "disposition":"retain","authority_kind":"direct","category":category,"type":kind,
            "lifecycle":"current","proposition":text,"authority_source_node_id":"",
            "grounding_source_node_id":"","reason":"direct source statement"
        })
    };
    let candidate = |category, kind, ownership, title, text| {
        json!({
            "authority_kind":"direct","category":category,"memory_type":kind,"temporal_status":"current",
            "ownership":ownership,"title":title,"content":text,"source_node_id":"accepted",
            "source_quote":text,"authority_source":null,"grounding_source":null,"routing_mentions":[]
        })
    };
    let schema = request["response_format"]["json_schema"]["name"]
        .as_str()
        .unwrap();
    let payload = || {
        serde_json::from_str::<Value>(
            request["messages"].as_array().unwrap().last().unwrap()["content"]
                .as_str()
                .unwrap(),
        )
        .unwrap()
    };
    let entity_reply = match schema {
        "insomnia_memory_entity_mentions" => {
            assert_eq!(request["model"], "extraction-fixture");
            let input = payload();
            let rows = input["memories"]
                .as_array()
                .unwrap()
                .iter()
                .map(|row| {
                    let key = row["memory_key"].as_str().unwrap().to_owned();
                    let spans = if row["content"].as_str().unwrap().starts_with("Lantern") {
                        json!([{"field":"content","text":"Lantern","occurrence":0}])
                    } else {
                        json!([])
                    };
                    (key, json!({"entity_mentions":spans}))
                })
                .collect::<serde_json::Map<_, _>>();
            Some(json!({"memories":rows}))
        }
        "entity_admission" => Some(json!({
            "decision":"create_new","reason":"named_referent","promotion_policy":"immediate",
            "entity_kind":"application","entity_summary":"Lantern release application"
        })),
        "entity_resolution" => {
            let first = payload()["candidates"].as_array().unwrap().is_empty();
            if first || fault == ProcessingFault::RecoverableReplies {
                Some(json!({
                    "decision":"create_new","reason":"named_referent","target_candidate_index":0,
                    "identity_relation":"related_distinct","mention_kind":if first { "application" } else { "service" }
                }))
            } else {
                Some(json!({
                    "decision":"resolve_existing","reason":"context_match","target_candidate_index":0,
                    "identity_relation":"same_identity","mention_kind":"application"
                }))
            }
        }
        _ => None,
    };
    if let Some(output) = entity_reply {
        return json!({"choices":[{"message":{"content":output.to_string()}}]});
    }
    if request["model"] == "live-fixture" {
        let shape = &request["response_format"]["json_schema"]["schema"]["properties"];
        let source_text = |id: &str| {
            if id == "accepted" {
                PROJECT
            } else {
                LIVE_FOLLOWUP
            }
        };
        let output = match schema {
            "insomnia_authority_disposition_ledger" => {
                let id = shape["turns"]["required"][0].as_str().unwrap();
                json!({"turns":{(id):[clause("fact","project",source_text(id))]},
                    "evidence_requests":[]})
            }
            "insomnia_memory_wording" => {
                let id = shape["candidates"]["items"]["properties"]["source_node_id"]["enum"][0]
                    .as_str()
                    .unwrap();
                let mut memory = candidate(
                    "fact",
                    "project",
                    "project",
                    "Lantern release checklist",
                    source_text(id),
                );
                memory["source_node_id"] = json!(id);
                json!({"candidates":[memory]})
            }
            "dream_pair_classification" => json!({
                "relation":if fault == ProcessingFault::RecoverableReplies { "duplicate_of" } else { "topical" },"direction":"undirected",
                "evidence":[{"side":"a","quote":"Lantern"},{"side":"b","quote":"Lantern"}]
            }),
            "dream_pair_verification" => json!({
                "relation_supported":if fault == ProcessingFault::RecoverableReplies { "uncertain" } else { "yes" },"direction_supported":"yes","evidence_supported":"yes"
            }),
            other => panic!("unexpected LIVE provider schema {other}"),
        };
        return json!({"choices":[{"message":{"content":output.to_string()}}]});
    }
    let output = match schema {
        "readiness_probe" => json!({"ok":true}),
        "ego_phy_draft" => json!({"paragraphs":[]}),
        "ego_phy_verify" => {
            json!({"checks":[],"continuity":{"judgment":"supported","hold_reason":""}})
        }
        "memory_web_audit_v3" => json!({
            "ego":{"candidates":[],"lookups":[]},
            "perception":{"candidates":[],"lookups":[]}
        }),
        // Repeated import exercises Dream across old and new Memory pairs.
        // This fixture isolates managed orchestration, not semantic linking.
        "dream_pair_classification" => json!({
            "relation":"none","direction":"none","evidence":[]
        }),
        "dream_pair_verification" => json!({
            "relation_supported":"yes","direction_supported":"yes","evidence_supported":"yes"
        }),
        "insomnia_authority_disposition_ledger" => json!({
            "turns":{"accepted":[clause("fact","project",PROJECT),clause("preference","communication",PRIVATE)]},
            "evidence_requests":[]
        }),
        "insomnia_memory_ownership" => json!({"ownership":{"g000":"project","g001":"user"}}),
        "insomnia_memory_wording" => json!({"candidates":[
            candidate("fact", "project", "project", "Amber checklist", PROJECT),
            candidate("preference","communication","user","Meeting window",PRIVATE)
        ]}),
        other => panic!("unexpected general provider schema {other}"),
    };
    json!({"choices":[{"message":{"content":output.to_string()}}]})
}

#[test]
fn live_cli_drains_entity_and_first_cycle_dream_then_reopens_without_inference() {
    exercise_live_cli(ProcessingFault::None);
}

#[test]
fn live_cli_recovers_bad_requests_and_settles_uncertain_dream_without_a_link() {
    exercise_live_cli(ProcessingFault::RecoverableReplies);
}

#[test]
fn live_cli_persists_provider_backpressure_as_a_retryable_episode() {
    exercise_live_cli(ProcessingFault::Backpressure);
}

fn exercise_live_cli(fault: ProcessingFault) {
    let provider = Provider::with_fault(fault);
    let cli = Cli::new(provider.addr.port());
    let rel = "./live.rel";
    let config = "live-runtime.cfg";
    let url = format!("http://{}", provider.addr);
    cli.add_key(config);
    cli.set_route(
        config,
        "general",
        "live-fixture",
        &url,
        &["--provider", "openai-ready"],
    );
    cli.set_route(
        config,
        "entity-extraction",
        "extraction-fixture",
        &url,
        &["--provider", "openai-ready"],
    );
    cli.set_route(
        config,
        "entity-resolution",
        "live-fixture",
        &url,
        &["--provider", "openai-ready"],
    );
    cli.set_route(
        config,
        "embedding",
        "embed-fixture",
        &url,
        &["--dimensions", "2"],
    );
    cli.json(&["rel", "create", rel]);
    let accept = |id, text, revision: u64, parent| {
        let submitted = cli.json(&[
            "rel",
            "conversation",
            "feed",
            rel,
            "chat",
            id,
            "--state-dir",
            "queue",
            "--content",
            text,
            "--revision",
            &revision.to_string(),
        ]);
        let revision = submitted["revision"].as_u64().unwrap().to_string();
        let mut finalize = vec![
            "rel",
            "conversation",
            "finalize",
            rel,
            "chat",
            id,
            "--state-dir",
            "queue",
            "--branch",
            "main",
            "--revision",
            &revision,
        ];
        if let Some(parent) = parent {
            finalize.extend(["--parent", parent]);
        }
        let finalized = cli.json(&finalize);
        cli.json(&["rel", "conversation", "episode", rel, "chat", id, id]);
        finalized["revision"].as_u64().unwrap()
    };
    let revision = accept("accepted", PROJECT, 0, None);
    let process = [
        "rel",
        "process",
        rel,
        "--config",
        config,
        "--until",
        "ready",
        "--max-episodes",
        "1",
    ];
    if fault == ProcessingFault::Backpressure {
        let (ok, output) = cli.execute(&process, b"").unwrap();
        assert!(!ok);
        let report: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(report["report"]["state"], "deferred");
        assert_eq!(report["report"]["retry"]["code"], "inference_backpressure");
        assert_eq!(report["report"]["insomnia"]["retrying"], 1);
        assert_eq!(report["report"]["insomnia"]["held"], 0);
        let status = cli.json(&["rel", "work", "status", rel]);
        assert_eq!(status["insomnia"]["retrying"], 1);
        let wait = status["insomnia"]["next_retry_ms"].as_u64().unwrap();
        thread::sleep(Duration::from_millis(wait + 20));
    }
    assert_eq!(cli.json(&process)["report"]["state"], "ready");
    accept("followup", LIVE_FOLLOWUP, revision, Some("accepted"));
    let before_followup = provider.calls.lock().unwrap().len();
    let ready = cli.json(&process);
    assert_eq!(ready["report"]["state"], "ready");
    for (stage, count) in [("entity_extraction", 2), ("entity", 2), ("dream", 2)] {
        let progress = ready["report"]["live_stages"]
            .as_array()
            .unwrap()
            .iter()
            .find(|item| item["stage"] == stage)
            .unwrap();
        assert_eq!(progress["state"], "complete");
        assert_eq!(progress["pending"], 0);
        assert_eq!(progress["completed"], count);
    }
    let after = provider.requests.load(Ordering::Relaxed);
    assert!(after > 3);
    {
        let calls = provider.calls.lock().unwrap();
        let followup = &calls[before_followup..];
        let index = |schema| {
            followup
                .iter()
                .position(|call| call == schema)
                .unwrap_or_else(|| panic!("missing {schema} in {followup:?}"))
        };
        assert!(index("insomnia_memory_entity_mentions") < index("dream_pair_classification"));
        assert!(index("dream_pair_classification") < index("entity_resolution"));
    }
    assert_eq!(cli.json(&process)["report"]["state"], "ready");
    assert_eq!(
        cli.json(&["rel", "entity-resolution", "status", rel])["progress"]["completed"],
        2
    );
    assert_eq!(
        cli.json(&["rel", "dream", "status", rel])["progress"]["completed"],
        2
    );
    assert_eq!(provider.requests.load(Ordering::Relaxed), after);
    let memory = cli.json(&["rel", "memory", "list", rel]);
    let id = memory["page"]["items"][0]["value"]["id"].as_str().unwrap();
    let graph = cli.json(&["rel", "graph", "neighbors", rel, id]);
    let dream_links: Vec<_> = graph["page"]["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["value"]["origin"] == "Dream" && item["value"]["active"] == true)
        .collect();
    if fault == ProcessingFault::RecoverableReplies {
        assert!(dream_links.is_empty());
        let entities = cli.json(&["rel", "entity", "list", rel]);
        assert_eq!(
            only(&entities["page"]["items"])["value"]["canonical_name"],
            "Lantern"
        );
        let calls = provider.calls.lock().unwrap();
        assert_eq!(
            calls
                .iter()
                .filter(|name| *name == "dream_pair_classification")
                .count(),
            1
        );
        assert_eq!(
            calls
                .iter()
                .filter(|name| *name == "dream_pair_verification")
                .count(),
            3
        );
        assert_eq!(
            calls
                .iter()
                .filter(|name| *name == "insomnia_memory_entity_mentions")
                .count(),
            3
        );
    } else {
        assert!(
            dream_links
                .iter()
                .any(|item| item["value"]["kind"] == "Topical")
        );
    }
    let verified = cli.json(&["rel", "verify", rel]);
    assert_eq!(verified["verified"], true);
    assert_eq!(verified["owner"]["memory_count"], 2);
}

fn decision_reply(state: &Value) -> Value {
    match state["operation"].as_str().unwrap() {
        "readiness_probe" => json!({
            "answers":{"readiness":{
                "type":"choice","choice":"ready",
                "probabilities":{"ready":1.0,"not_ready":0.0}
            }}
        }),
        "refine_query_rewrite" => {
            assert_eq!(state["current_query"], QUERY);
            assert_eq!(state["refinement"], REFINEMENT);
            json!({"version":1,"query":REWRITTEN})
        }
        operation @ ("memory_query" | "refine_query") => {
            let query = if operation == "memory_query" {
                QUERY
            } else {
                REWRITTEN
            };
            assert_eq!(state["query"], query);
            let candidate = only(&state["candidates"]);
            assert_eq!(candidate["content"], PROJECT);
            json!({"version":1,"approved":[candidate["memory"]]})
        }
        other => panic!("unexpected decision operation {other}"),
    }
}

struct Cli {
    root: PathBuf,
    previous_dir: PathBuf,
    _cwd: MutexGuard<'static, ()>,
    _key_store: MockMasterKeyStore,
}

impl Cli {
    fn new(port: u16) -> Self {
        // Relative CLI paths, including the default config, use a fixture cwd.
        static CWD: Mutex<()> = Mutex::new(());
        let cwd = CWD.lock().unwrap_or_else(|error| error.into_inner());
        let parent = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
        fs::create_dir_all(&parent).unwrap();
        let root = parent.join(format!("operational-{}-{port}", std::process::id()));
        fs::create_dir(&root).unwrap();
        let previous_dir = std::env::current_dir().unwrap();
        let key_store = mock_master_key_store();
        std::env::set_current_dir(&root).unwrap();
        Self {
            root,
            previous_dir,
            _cwd: cwd,
            _key_store: key_store,
        }
    }

    fn add_key(&self, path: &str) {
        let config_path = self.root.join(path);
        if !config_path.exists() {
            ReliquaryConfig::new_blank(&config_path).save().unwrap();
        }
        let args = [
            "--config",
            path,
            "config",
            "credential",
            "add-api-key",
            CREDENTIAL,
            "--stdin",
        ];
        let input = format!("{KEY}\n");
        let (ok, output) = self.execute(&args, input.as_bytes()).unwrap();
        assert!(ok, "add-api-key failed: {output}");
    }

    fn set_route(&self, path: &str, slot: &str, model: &str, url: &str, options: &[&str]) {
        let action = format!("set-{slot}");
        let mut args = vec![
            "--config",
            path,
            "config",
            "model",
            &action,
            "--model",
            model,
            "--url",
            url,
            "--credential",
            CREDENTIAL,
        ];
        args.extend_from_slice(options);
        self.json(&args);
    }

    fn run(&self, args: &[&str]) -> String {
        let (ok, output) = self
            .execute(args, b"")
            .unwrap_or_else(|error| panic!("{args:?} failed: {error}"));
        assert!(ok, "{args:?} failed: {output}");
        output
    }

    fn execute(&self, args: &[&str], input: &[u8]) -> Result<(bool, String), ProductError> {
        let args = args.iter().map(|arg| (*arg).to_owned()).collect();
        let mut output = Vec::new();
        let status = super::run_cli(args, input, &mut output);
        let output = String::from_utf8(output).unwrap();
        assert!(!output.contains(KEY), "credential leaked in stdout");
        if let Err(error) = &status {
            assert!(!error.message().contains(KEY), "credential leaked in error");
        }
        status.map(|ok| (ok, output))
    }

    fn json(&self, args: &[&str]) -> Value {
        serde_json::from_str(&self.run(args)).unwrap()
    }
}

impl Drop for Cli {
    fn drop(&mut self) {
        std::env::set_current_dir(&self.previous_dir).unwrap();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn only(items: &Value) -> &Value {
    let items = items.as_array().expect("expected a JSON array");
    assert_eq!(items.len(), 1, "{items:?}");
    &items[0]
}

#[test]
fn native_import_provider_refusal_emits_blocked_receipt_and_resumes_without_reembedding() {
    let provider = Provider::with_fault(ProcessingFault::EntityBlocked);
    let cli = Cli::new(provider.addr.port());
    let (rel, phy, config, input) = ("block.rel", "block.phy", "block.cfg", "block.json");
    let base = format!("http://{}", provider.addr);
    cli.add_key(config);
    for (route, model) in [
        ("general", "fixture"),
        ("entity-extraction", "extraction-fixture"),
        ("entity-resolution", "fixture"),
    ] {
        cli.set_route(config, route, model, &base, &["--provider", "openai-ready"]);
    }
    cli.set_route(config, "general-decision", "decision-fixture", &base, &[]);
    cli.set_route(
        config,
        "embedding",
        "embed-fixture",
        &base,
        &["--dimensions", "2"],
    );
    cli.json(&["rel", "create", rel]);
    cli.json(&["phy", "create", phy]);
    fs::write(
        input,
        json!([{
            "id":"chat","current_node":"accepted","mapping":{
                "accepted":{"id":"accepted","parent":null,"children":[],"message":{
                    "id":"accepted","author":{"role":"user"},"create_time":1000,
                    "content":{"content_type":"text","parts":[format!("{PROJECT} {PRIVATE}")]}
                }}
            }
        }])
        .to_string(),
    )
    .unwrap();
    let imported = cli.json(&[
        "rel", "import", rel, "--source", input, "--format", "chatgpt",
    ]);
    // The one-click import must preserve the existing native report projection.
    let (ok, output) = cli
        .execute(
            &[
                "rel",
                "import",
                rel,
                "--source",
                input,
                "--format",
                "chatgpt",
                "--process",
                "--config",
                config,
                "--phy",
                phy,
            ],
            b"",
        )
        .unwrap();
    assert!(!ok);
    assert!(!output.contains("UNTRUSTED_FIXTURE_SENTINEL"));
    let response: Value = serde_json::from_str(&output).unwrap();
    let held = &response["processing"];
    assert_eq!(held["report"]["state"], "held");
    let blocked = &held["report"]["blocked"];
    assert_eq!(blocked["provider_status"], 403);
    assert_eq!(blocked["stage"], "entity_resolution");
    assert_eq!(blocked["route"], "general");
    assert_eq!(blocked["retryable"], false);
    assert!(
        blocked["provider_request_correlation"]
            .as_str()
            .is_some_and(|id| id.len() == 32)
    );
    assert!(held["report"]["retry"].is_null());
    assert_eq!(held["report"]["stages"][1]["state"], "complete");
    assert_eq!(held["report"]["stages"][3]["state"], "held");
    let count = |schema: &str| {
        provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|call| call.as_str() == schema)
            .count()
    };
    assert_eq!(
        count("entity_resolution"),
        1,
        "no automatic provider refusal retry"
    );
    let vectors = count("embedding_imported_memory");
    assert!(vectors > 0);
    let extraction = count("insomnia_memory_entity_mentions");
    // An explicit operator retry uses the same accepted owners and vectors.
    let resumed = cli.json(&[
        "rel",
        "work",
        "lifecycle",
        rel,
        "--import",
        imported["import_id"].as_str().unwrap(),
        "--phy",
        phy,
        "--config",
        config,
        "--resume-paused",
    ]);
    assert_eq!(resumed["report"]["state"], "ready");
    assert_eq!(resumed["status"]["disposition"], "complete");
    assert_eq!(count("embedding_imported_memory"), vectors);
    assert_eq!(count("insomnia_memory_entity_mentions"), extraction);
}

#[test]
fn configured_cli_import_processes_routes_and_reopens_grounded_memories() {
    let provider = Provider::with_fault(ProcessingFault::SlowInsomnia);
    let cli = Cli::new(provider.addr.port());
    let (rel, phy, config, input, commands) = (
        "./project.rel",
        "./user.phy",
        "runtime.cfg",
        "conversations.json",
        "commands.jsonl",
    );
    let base = format!("http://{}", provider.addr);
    cli.add_key(config);
    cli.set_route(
        config,
        "general",
        "fixture",
        &base,
        &["--provider", "openai-ready"],
    );
    cli.set_route(config, "general-decision", "decision-fixture", &base, &[]);
    cli.set_route(
        config,
        "entity-resolution",
        "fixture",
        &base,
        &["--provider", "openai-ready"],
    );
    cli.set_route(
        config,
        "embedding",
        "embed-fixture",
        &base,
        &["--dimensions", "2"],
    );
    let source_text = format!("{PROJECT} {PRIVATE}");
    let export = json!([{
        "id":"chat","current_node":"accepted","mapping":{
            "accepted":{"id":"accepted","parent":null,"children":[],"message":{
                "id":"accepted","author":{"role":"user"},"create_time":1000,
                "content":{"content_type":"text","parts":[source_text]}
            }}
        }
    }]);
    fs::write(cli.root.join(input), export.to_string()).unwrap();

    let offline = cli.json(&["--config", config, "config", "verify"]);
    assert_eq!(offline["operation"], "config_verify");
    assert_eq!(offline["online"], false);
    assert_eq!(provider.requests.load(Ordering::Relaxed), 0);
    assert_eq!(
        cli.json(&["--config", config, "config", "verify", "--online"])["online"],
        true
    );
    assert_eq!(provider.requests.load(Ordering::Relaxed), 4);
    assert_eq!(
        cli.json(&[
            "--config",
            config,
            "config",
            "verify",
            "--online",
            "--route",
            "embedding"
        ])["readiness"],
        "provider route probed: embedding"
    );
    assert_eq!(provider.requests.load(Ordering::Relaxed), 5);
    cli.set_route(
        config,
        "entity-extraction",
        "extraction-fixture",
        &base,
        &["--provider", "openai-ready"],
    );

    let owners = [("rel", rel), ("phy", phy)];
    let [rel_id, phy_id] = owners.map(|(family, path)| {
        let created = cli.json(&[family, "create", path]);
        assert_eq!(created["owner"]["memory_count"], 0);
        created["owner"]["owner_id"].as_str().unwrap().to_owned()
    });

    let imported = cli.json(&[
        "rel", "import", rel, "--source", input, "--format", "chatgpt",
    ]);
    assert_eq!(imported["coverage"]["turns"], 1);
    assert_eq!(imported["staged"]["already_staged"], false);
    let import_id = imported["import_id"].as_str().unwrap();
    let process = [
        "rel",
        "process",
        rel,
        "--config",
        config,
        "--until",
        "ready",
        "--import",
        import_id,
        "--phy",
        phy,
        "--max-episodes",
        "1",
    ];
    let status = || {
        cli.json(&[
            "rel", "dream", "status", rel, "--import", import_id, "--phy", phy,
        ])
    };
    let before_dream = status();
    assert_eq!(before_dream["progress"]["import_id"], import_id);
    assert!(before_dream["progress"]["rel"].is_null());
    assert!(before_dream["progress"]["phy"].is_null());
    let mut through_entity = process;
    through_entity[6] = "entity-resolution";
    // The dispatcher uses this exact runner with stderr; direct its output
    // through a buffered file and verify a heartbeat is readable *before*
    // the intentionally slow provider call/process finishes.
    let progress_file = cli.root.join("redirected-progress.jsonl");
    let mut output = std::io::BufWriter::new(fs::File::create(&progress_file).unwrap());
    let done = AtomicBool::new(false);
    let entity = thread::scope(|scope| {
        let seen = scope.spawn(|| {
            let deadline = std::time::Instant::now() + Duration::from_secs(10);
            while std::time::Instant::now() < deadline && !done.load(Ordering::Acquire) {
                let lines = fs::read_to_string(&progress_file).unwrap_or_default();
                if lines
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .any(|value| {
                        value["operation"] == "live_status"
                            && value["event"] == "heartbeat"
                            && value["status"]["items"].as_array().is_some_and(|rows| {
                                rows.iter().any(|row| {
                                    row["stage"] == "insomnia" && row["state"] == "waiting"
                                })
                            })
                    })
                {
                    return true;
                }
                thread::sleep(Duration::from_millis(25));
            }
            false
        });
        let runtime = super::operational::runtime(config).unwrap();
        let host = super::local_host::LocalHost::open(
            rel,
            Some(phy),
            super::local_host::RelAccess::Operate,
        )
        .unwrap();
        let result = super::operational::run_selected_processing_with_progress(
            &host,
            &runtime,
            Some(import_id),
            1,
            "entity-resolution",
            None,
            None,
            true,
            false,
            &mut output,
        );
        done.store(true, Ordering::Release);
        assert!(
            seen.join().unwrap(),
            "redirected heartbeat was not visible during slow inference"
        );
        result.unwrap()
    });
    let progress_events = fs::read_to_string(&progress_file).unwrap();
    let events: Vec<Value> = progress_events
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.first().unwrap()["event"], "start");
    assert_eq!(events.last().unwrap()["event"], "terminal");
    assert!(
        events.last().unwrap()["destination_status"]["items"]
            .as_array()
            .is_some_and(|items| !items.is_empty()),
        "terminal job lost its routed owner cut"
    );
    for owner in ["status", "destination_status"] {
        let items = events.last().unwrap()[owner]["items"].as_array().unwrap();
        assert!(!items.is_empty());
        assert!(
            items.iter().all(|item| item["state"] == "complete"),
            "selected Entity target is complete, even while import remains open"
        );
    }

    assert_eq!(entity["ok"], true);
    assert_eq!(entity["report"]["state"], "incomplete");
    assert_eq!(entity["report"]["insomnia"]["complete"], 1);
    assert_eq!(entity["report"]["insomnia"]["import_complete"], false);
    let stages = entity["report"]["stages"].as_array().unwrap();
    assert_eq!(
        stages
            .iter()
            .map(|stage| stage["stage"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["entity_extraction", "vectors", "dream", "entity"]
    );
    assert!(stages.iter().all(|stage| stage["state"] == "complete"));
    assert_eq!(stages[0]["completed"], 2);
    assert_eq!(stages[1]["completed"], 2);
    assert_eq!(stages[2]["completed"], 2);
    assert_eq!(stages[3]["completed"], 1);
    let after_dream = status();
    for owner in ["rel", "phy"] {
        assert_eq!(after_dream["progress"][owner]["source_total"], 1);
        assert_eq!(after_dream["progress"][owner]["settled"], 1);
        assert_eq!(after_dream["progress"][owner]["remaining"], 0);
        assert!(after_dream["progress"][owner]["capture_pairs"].is_null());
    }
    let no_phy = cli.json(&["rel", "dream", "status", rel, "--import", import_id]);
    assert!(no_phy["progress"]["phy"].is_null());
    let settled_phy = cli.json(&["phy", "memory", "list", phy]);
    assert!(matches!(
        only(&settled_phy["page"]["items"])["value"]["lifecycle_state"].as_str(),
        Some("knowledge" | "canonical")
    ));
    assert_eq!(
        cli.json(&["rel", "source", "status", rel, "--import", import_id])["status"]["state"],
        "staged"
    );
    let entities = cli.json(&["rel", "entity", "list", rel]);
    assert_eq!(
        only(&entities["page"]["items"])["value"]["canonical_name"],
        "Lantern"
    );
    let tracked_calls = || {
        provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|schema| {
                matches!(
                    schema.as_str(),
                    "insomnia_memory_entity_mentions" | "entity_resolution"
                )
            })
            .count()
    };
    let after = tracked_calls();
    assert_eq!(after, 3);
    assert_eq!(cli.json(&through_entity)["ok"], true);
    assert_eq!(tracked_calls(), after);

    let with_live_status = [process.as_slice(), &["--live-status"]].concat();
    let report = cli.json(&with_live_status);
    assert_eq!(report["report"]["state"], "ready");
    assert_eq!(report["report"]["import_id"], import_id);
    assert_eq!(report["report"]["insomnia"]["rel_memories"], 1);
    assert_eq!(report["report"]["insomnia"]["phy_memories"], 1);
    assert_eq!(report["report"]["insomnia"]["import_complete"], true);
    assert_eq!(status()["progress"], after_dream["progress"]);
    let sealed_requests = tracked_calls();
    let sealed_entity = cli.json(&through_entity);
    assert_eq!(sealed_entity["ok"], true);
    assert_eq!(sealed_entity["report"]["insomnia"]["import_complete"], true);
    assert_eq!(sealed_entity["report"]["stages"][1]["completed"], 2);
    assert_eq!(sealed_entity["report"]["stages"][2]["completed"], 2);
    assert_eq!(sealed_entity["report"]["stages"][3]["state"], "complete");
    assert_eq!(tracked_calls(), sealed_requests);
    assert_eq!(cli.json(&process)["report"]["state"], "ready");
    let resume = cli.json(&[
        "rel",
        "work",
        "resume",
        rel,
        "--import",
        import_id,
        "--config",
        config,
        "--phy",
        phy,
        "--live-status",
    ]);
    assert_eq!(resume["operation"], "process");
    assert_eq!(resume["report"]["state"], "ready");

    let search = cli.json(&[
        "rel", "search", rel, "--mode", "hybrid", "--query", QUERY, "--config", config,
    ]);
    assert_eq!(search["result"]["memories_without_vectors"], 0);
    let memory = only(&search["result"]["memories"]);
    assert_eq!(memory["content"], PROJECT);
    assert!(memory["semantic_score"].as_f64().unwrap() > 0.0);
    let id = memory["memory_id"].as_str().unwrap();
    assert_eq!(memory["source"]["node_id"], "accepted");
    assert_eq!(memory["source"]["owner_id"], rel_id.as_str());

    let query = cli.json(&["rel", "query", rel, "--query", QUERY, "--config", config]);
    let preview = &query["result"]["preview"];
    assert_eq!(only(&preview["memories"])["memory_id"], id);
    assert_eq!(preview["cut"]["owner_id"], rel_id.as_str());

    let script = [
        json!({"request_id":1,"command":"query","text":QUERY}),
        json!({"request_id":2,"command":"refine","text":REFINEMENT}),
        json!({"request_id":3,"command":"traverse","memory_ids":[id]}),
    ];
    let jsonl = script.map(|row| row.to_string()).join("\n");
    fs::write(cli.root.join(commands), jsonl).unwrap();
    let replies: Vec<Value> = cli
        .run(&[
            "rel",
            "interact",
            rel,
            "--config",
            config,
            "--commands",
            commands,
        ])
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(replies.len(), 3);
    for (index, operation) in ["query", "refine", "traverse"].iter().enumerate() {
        assert_eq!(replies[index]["request_id"], (index + 1) as u64);
        assert_eq!(replies[index]["result"]["operation"], *operation);
    }
    assert_eq!(
        only(&replies[0]["result"]["outcome"]["preview"]["memories"])["memory_id"],
        id
    );
    let refined = &replies[1]["result"]["outcome"]["preview"];
    assert_eq!(refined["query"], REWRITTEN);
    assert_eq!(only(&refined["memories"])["memory_id"], id);
    let traversed = &replies[2]["result"]["outcome"];
    let anchor = only(&traversed["anchors"]);
    // The one REL Memory is a real anchor with no Memory neighbors.
    assert_eq!(anchor["anchor"], id);
    assert_eq!(anchor["unseen_neighbors"], 0);
    assert_eq!(anchor["relations"], json!([]));
    assert_eq!(traversed["preview"]["memories"], json!([]));

    let rel_proof = cli.json(&["rel", "memory", "provenance", rel, id]);
    let proof = &only(&rel_proof["page"]["items"])["value"];
    assert_eq!(proof["memory_id"], id);
    assert_eq!(proof["body_id"], memory["body_id"]);
    assert_eq!(proof["revision"], memory["revision"]);
    assert_eq!(proof["availability"], "available");
    assert_eq!(proof["source_turn"]["conversation_id"], "chat");
    assert_eq!(proof["source_turn"]["node_id"], "accepted");
    assert_eq!(proof["source_turn"]["content"], source_text);

    let private = cli.json(&["phy", "memory", "list", phy]);
    let private = &only(&private["page"]["items"])["value"];
    assert_eq!(private["content"], PRIVATE);
    let private_id = private["id"].as_str().unwrap();
    let private_proof = cli.json(&["phy", "memory", "provenance", phy, private_id]);
    let proof = &only(&private_proof["page"]["items"])["value"];
    assert_eq!(proof["memory_id"], private_id);
    assert_eq!(proof["availability"], "restricted");
    assert!(proof["source_turn"].is_null());
    let paired_proof = cli.json(&["phy", "memory", "provenance", phy, private_id, "--rel", rel]);
    let proof = &only(&paired_proof["page"]["items"])["value"];
    assert_eq!(proof["availability"], "available");
    assert_eq!(proof["source_turn"]["node_id"], "accepted");

    for ((family, path), id) in owners.into_iter().zip([rel_id, phy_id]) {
        let verified = cli.json(&[family, "verify", path]);
        assert_eq!(verified["verified"], true);
        assert_eq!(verified["owner"]["owner_id"], id.as_str());
        assert_eq!(verified["owner"]["memory_count"], 1);
    }
}

#[test]
fn live_stage_status_and_run_use_the_root_coordinator() {
    let cli = Cli::new(0);
    let rel = "./live.rel";
    cli.json(&["rel", "create", rel, "--json"]);
    let config = "live-runtime.cfg";
    cli.add_key(config);
    cli.set_route(
        config,
        "entity-resolution",
        "entity-fixture",
        "http://127.0.0.1:1",
        &["--provider", "openai-ready"],
    );
    for stage in ["entity-resolution", "dream"] {
        let status = cli.json(&["rel", stage, "status", rel, "--json"]);
        assert_eq!(status["progress"]["state"], "complete");
        assert_eq!(status["progress"]["completed"], 0);
        let run = cli.json(&["rel", stage, "run", rel, "--config", config, "--json"]);
        assert_eq!(run["report"]["state"], "ready");
        assert_eq!(
            run["report"]["live_stages"]
                .as_array()
                .unwrap()
                .last()
                .unwrap()["state"],
            "complete"
        );
    }
}

#[test]
fn online_model_probe_failure_reports_preserved_model_selection() {
    let provider = Provider::with_fault(ProcessingFault::ProbeUnavailable);
    let cli = Cli::new(provider.addr.port());
    let path = "unavailable-model.cfg";
    cli.add_key(path);
    cli.set_route(
        path,
        "general",
        "unavailable-fixture-model",
        &format!("http://{}", provider.addr),
        &["--provider", "openai-ready"],
    );
    let before = fs::read(cli.root.join(path)).unwrap();
    let error = cli
        .execute(
            &[
                "config", "verify", "--online", "--route", "general", "--config", path,
            ],
            b"",
        )
        .unwrap_err();
    let message = error.message();
    assert!(message.contains("unavailable-fixture-model"));
    assert!(message.contains("general provider probe failed"));
    assert!(message.contains("config model set-general"));
    assert_eq!(provider.requests.load(Ordering::Relaxed), 1);
    assert_eq!(fs::read(cli.root.join(path)).unwrap(), before);
}

#[test]
fn existing_legacy_model_routes_are_advised_but_not_rewritten() {
    let cli = Cli::new(1);
    let path = "legacy.cfg";
    cli.add_key(path);
    cli.set_route(
        path,
        "entity-resolution-decision",
        "typesafe/jev-1.13",
        "http://127.0.0.1:1",
        &[],
    );
    let bytes = fs::read(cli.root.join(path)).unwrap();
    let show = cli.json(&["config", "show", "--config", path]);
    assert!(show["routes"]["models.general"].is_null());
    assert_eq!(
        show["routes"]["models.entity_resolution_decision"]["model"],
        "typesafe/jev-1.13"
    );
    assert_eq!(
        show["model_advisories"],
        json!([{
            "route":"models.entity_resolution_decision", "model":"typesafe/jev-1.13", "suggested_model":"typesafe/jev-1.16",
            "reason":"legacy_default", "update_command":"config model set-entity-resolution-decision"
        }])
    );
    assert_eq!(fs::read(cli.root.join(path)).unwrap(), bytes);
}

#[test]
fn config_commands_default_to_binary_config_and_reject_invalid_mutations() {
    let cli = Cli::new(1);
    let path = "reliquary.cfg";
    let config_path = cli.root.join(path);
    let key_path = cli.root.join("reliquary.master-key.json");
    let defaults = cli.json(&["config", "show"]);
    assert_eq!(defaults["routes"]["models.general"]["model"], "gpt-6-luna");
    assert_eq!(
        defaults["routes"]["models.insomnia"]["model"],
        "gpt-6.2-sol"
    );
    assert_eq!(
        defaults["routes"]["models.insomnia_metadata"]["model"],
        "gpt-6-luna"
    );
    assert_eq!(
        defaults["routes"]["models.entity_extraction"]["model"],
        "gpt-6.2-sol"
    );
    assert_eq!(
        defaults["routes"]["models.entity_resolution"]["model"],
        "gpt-6.2-sol"
    );
    assert_eq!(defaults["routes"]["models.dream"]["model"], "gpt-6-luna");
    assert_eq!(
        defaults["routes"]["models.entity_resolution_decision"]["model"],
        "typesafe/jev-1.16"
    );
    assert_eq!(
        defaults["routes"]["models.embedding"]["model"],
        "qwen/qwen3-embedding-8b"
    );
    assert_eq!(defaults["model_advisories"], json!([]));
    assert!(defaults["routes"]["models.general_decision"].is_null());
    assert!(defaults["routes"]["models.memory_retrieval_decision"].is_null());
    assert_eq!(defaults["credentials"], json!([]));
    assert_eq!(
        cli.json(&["config", "credential", "list"])["credentials"],
        json!([])
    );
    assert!(!config_path.exists() && !key_path.exists());
    cli.add_key(path);
    cli.set_route(
        path,
        "general",
        "test-model",
        "https://offline.example.invalid/completions",
        &["--provider", "openai-ready"],
    );
    let original = fs::read(&config_path).unwrap();
    assert!(!key_path.exists());
    let show = cli.json(&["config", "show"]);
    assert_eq!(show["routes"]["models.general"]["model"], "test-model");
    assert!(show["routes"]["models.memory_retrieval_decision"].is_null());
    let list = cli.json(&["config", "credential", "list"]);
    assert_eq!(list["credentials"], show["credentials"]);
    assert_eq!(list["credentials"][0]["auth_kind"], "ApiKey");
    let verify = cli.json(&["config", "verify"]);
    assert!(
        verify["readiness"]
            .as_str()
            .unwrap()
            .contains("memory_retrieval=general")
    );
    let fail = |args: &[&str], kind: &str| {
        let error = cli.execute(args, b"").unwrap_err();
        assert_eq!(super::error_json(&error)["kind"], kind);
    };
    fail(
        &["config", "credential", "remove", CREDENTIAL],
        "unauthorized",
    );
    fail(
        &["config", "credential", "refresh-codex", CREDENTIAL],
        "unauthorized",
    );
    assert_eq!(fs::read(&config_path).unwrap(), original);
    assert!(!key_path.exists());

    let copied_path = cli.root.join("copied.cfg");
    let verify_copy = ["--config", "copied.cfg", "config", "verify"];
    fs::write(&copied_path, &original).unwrap();
    fail(&verify_copy, "unauthorized");
    fs::remove_file(&copied_path).unwrap();
    cli.add_key("copied.cfg");
    fs::write(&copied_path, &original).unwrap();
    fail(&verify_copy, "unauthorized");
    cli.json(&["config", "model", "clear-general"]);
    cli.json(&["config", "credential", "remove", CREDENTIAL]);
    assert_eq!(
        cli.json(&["config", "credential", "list"])["credentials"],
        json!([])
    );
    fs::write(&config_path, b"not a configuration").unwrap();
    fail(&["config", "verify"], "invalid_input");
}

#[test]
fn managed_cli_reuses_native_workers_and_durable_owner_status() {
    // This regression exercises multiple complete imports plus both managed
    // owner stages and rollback checks. Keep an explicit finite fixture cap.
    let provider = Provider::with_limit(ProcessingFault::None, 128);
    let cli = Cli::new(provider.addr.port());
    let rel = "managed.rel";
    let phy = "managed.phy";
    let config = "managed.cfg";
    let profile = "private-profile";
    cli.json(&["rel", "create", rel]);
    cli.json(&["phy", "create", phy]);
    fs::create_dir(profile).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(profile, fs::Permissions::from_mode(0o700)).unwrap();
    }
    let initial_rel = fs::read(rel).unwrap();
    let initial_phy = fs::read(phy).unwrap();
    let initial = cli.json(&["rel", "managed", "status", rel, "--phy", phy]);
    assert_eq!(
        initial["durable"]["rel_perception"]["bootstrap_complete"],
        false
    );
    assert_eq!(
        initial["durable"]["phy_perception"]["bootstrap_complete"],
        false
    );
    assert!(initial["durable"]["rel_ego_revision"].is_null());
    assert_eq!(fs::read(rel).unwrap(), initial_rel);
    assert_eq!(fs::read(phy).unwrap(), initial_phy);
    for args in [
        vec!["rel", "ego", "run", rel, "--phy", phy],
        vec![
            "rel",
            "managed",
            "run",
            rel,
            "--phy",
            phy,
            "--profile-dir",
            profile,
            "--wait-seconds",
            "0",
        ],
        vec!["rel", "perception", "status", rel],
        vec![
            "rel",
            "managed",
            "run",
            rel,
            "--phy",
            phy,
            "--profile-dir",
            "nonexistent",
        ],
    ] {
        assert!(cli.execute(&args, b"").is_err(), "{args:?}");
    }
    assert_eq!(fs::read(rel).unwrap(), initial_rel);
    assert_eq!(fs::read(phy).unwrap(), initial_phy);
    assert_eq!(provider.requests.load(Ordering::Relaxed), 0);

    let base = format!("http://{}", provider.addr);
    cli.add_key(config);
    cli.set_route(
        config,
        "general",
        "fixture",
        &base,
        &["--provider", "openai-ready"],
    );
    let (ok, output) = cli
        .execute(
            &[
                "rel",
                "managed",
                "run",
                rel,
                "--phy",
                phy,
                "--profile-dir",
                profile,
                "--config",
                config,
                "--import-drain",
                "--json",
            ],
            b"",
        )
        .unwrap();
    assert!(!ok);
    let blocked: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(blocked["stages"]["rel_perception"], "blocked_configuration");
    assert_eq!(blocked["stages"]["rel_ego"], "blocked_configuration");
    assert_eq!(blocked["stages"]["phy_ego"], "pending");
    assert_eq!(provider.requests.load(Ordering::Relaxed), 0);
    cli.set_route(config, "general-decision", "decision-fixture", &base, &[]);
    cli.set_route(
        config,
        "embedding",
        "embed-fixture",
        &base,
        &["--dimensions", "2"],
    );
    let progress_file = cli.root.join("managed-progress.jsonl");
    let mut output = std::io::BufWriter::new(fs::File::create(&progress_file).unwrap());
    let done = AtomicBool::new(false);
    let result = thread::scope(|scope| {
        let observed = scope.spawn(|| {
            let deadline = std::time::Instant::now() + Duration::from_secs(15);
            while std::time::Instant::now() < deadline && !done.load(Ordering::Acquire) {
                let records = fs::read_to_string(&progress_file).unwrap_or_default();
                if records
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .any(|record| {
                        record["operation"] == "managed_progress"
                            && matches!(
                                record["event"].as_str(),
                                Some("heartbeat" | "stage_transition")
                            )
                            && record["rel"]["owner_kind"] == "rel"
                            && record["phy"]["owner_kind"] == "phylactery"
                    })
                {
                    return true;
                }
                thread::sleep(Duration::from_millis(25));
            }
            false
        });
        let args = [
            "run",
            rel,
            "--phy",
            phy,
            "--profile-dir",
            profile,
            "--config",
            config,
            "--wait-seconds",
            "30",
            "--live-status",
        ]
        .map(str::to_owned);
        let result = super::managed_stage::run_with_progress("managed", &args, &mut output);
        done.store(true, Ordering::Release);
        assert!(
            observed.join().unwrap(),
            "managed progress was not visible before completion"
        );
        result.unwrap()
    });
    let events: Vec<Value> = fs::read_to_string(&progress_file)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(events.first().unwrap()["event"], "start");
    assert_eq!(events.last().unwrap()["event"], "terminal");
    assert_eq!(events.last().unwrap()["durable"], result["durable"]);
    assert!(!serde_json::to_string(&events).unwrap().contains(KEY));
    assert_eq!(result["status"], "quiescent");
    assert_eq!(
        result["durable"]["rel_perception"]["bootstrap_complete"],
        true
    );
    assert_eq!(
        result["durable"]["phy_perception"]["bootstrap_complete"],
        true
    );
    assert_eq!(result["durable"]["rel_ego_current"], true);
    assert_eq!(result["durable"]["phy_ego_current"], true);
    let reopened = cli.json(&["rel", "managed", "status", rel, "--phy", phy]);
    assert_eq!(reopened["durable"], result["durable"]);
    let again = cli.json(&[
        "rel",
        "managed",
        "run",
        rel,
        "--phy",
        phy,
        "--profile-dir",
        profile,
        "--config",
        config,
        "--wait-seconds",
        "30",
    ]);
    assert_eq!(
        again["durable"], result["durable"],
        "completed publications must not repeat"
    );
    // Route one accepted synthetic private Memory through the normal CLI
    // import pipeline after bootstrap. Five distinct changes are required
    // for a routine Ego refresh, so current=false is not failure here.
    cli.set_route(
        config,
        "entity-extraction",
        "extraction-fixture",
        &base,
        &["--provider", "openai-ready"],
    );
    cli.set_route(
        config,
        "entity-resolution",
        "fixture",
        &base,
        &["--provider", "openai-ready"],
    );
    let input = "managed-new-import.json";
    fs::write(
        input,
        json!([{
            "id":"managed-chat","current_node":"accepted","mapping":{
                "accepted":{"id":"accepted","parent":null,"children":[],"message":{
                    "id":"accepted","author":{"role":"user"},"create_time":1000,
                    "content":{"content_type":"text","parts":[format!("{PROJECT} {PRIVATE}")]}
                }}
            }
        }])
        .to_string(),
    )
    .unwrap();
    let imported = cli.json(&[
        "rel", "import", rel, "--source", input, "--format", "chatgpt",
    ]);
    let import_id = imported["import_id"].as_str().unwrap();
    assert_eq!(
        cli.json(&[
            "rel",
            "process",
            rel,
            "--config",
            config,
            "--until",
            "ready",
            "--import",
            import_id,
            "--phy",
            phy,
            "--max-episodes",
            "1",
        ])["ok"],
        true
    );
    assert_eq!(cli.json(&["phy", "info", phy])["owner"]["memory_count"], 1);
    let below_cadence = cli.json(&[
        "rel",
        "managed",
        "run",
        rel,
        "--phy",
        phy,
        "--profile-dir",
        profile,
        "--config",
        config,
        "--wait-seconds",
        "30",
    ]);
    assert_eq!(below_cadence["status"], "quiescent");
    assert_eq!(below_cadence["durable"]["rel_ego_current"], false);
    assert_eq!(below_cadence["durable"]["phy_ego_current"], false);
    assert_eq!(below_cadence["durable"]["phy_ego_shared_idle"], true);
    assert_eq!(
        below_cadence["durable"]["phy_ego_revision"],
        result["durable"]["phy_ego_revision"],
    );

    let drained = cli.json(&[
        "rel",
        "managed",
        "run",
        rel,
        "--phy",
        phy,
        "--profile-dir",
        profile,
        "--config",
        config,
        "--wait-seconds",
        "30",
        "--import-drain",
        "--retry-held-ego",
        "--json",
    ]);
    assert_eq!(drained["status"], "quiescent");
    assert_eq!(drained["durable"]["rel_ego_current"], true);
    assert_eq!(drained["durable"]["phy_ego_current"], true);
    assert_eq!(drained["stages"]["rel_ego"], "complete");
    assert_eq!(drained["stages"]["phy_ego"], "complete");
    assert_eq!(drained["retried_ego_verifications"], 0);

    // The smallest managed wait is an upper bound, not a scheduling
    // guarantee on a loaded host. Existing settled work may confirm within
    // it, or safely defer and resume without repeating accepted native work.
    let native_calls = || {
        provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .filter(|name| {
                matches!(
                    name.as_str(),
                    "insomnia_authority_disposition_ledger" | "insomnia_memory_wording"
                )
            })
            .count()
    };
    let native_before = native_calls();
    let mut settled_args = [
        "rel",
        "work",
        "lifecycle",
        rel,
        "--import",
        import_id,
        "--perception",
        "--phy",
        phy,
        "--profile-dir",
        profile,
        "--config",
        config,
        "--wait-seconds",
        "1",
    ];
    let (ok, output) = cli.execute(&settled_args, b"").unwrap();
    let settled: Value = serde_json::from_str(&output).unwrap();
    if ok {
        assert_eq!(settled["status"]["disposition"], "complete");
    } else {
        assert_eq!(settled["status"]["disposition"], "deferred");
        assert_eq!(settled["status"]["phase"], "perception");
        assert_eq!(
            settled["status"]["diagnostic_code"],
            "managed_work_wait_elapsed"
        );
        assert!(settled["status"]["retry_at_unix_ms"].is_null());
        assert_eq!(settled["status"]["retry_counts"], json!({}));
        *settled_args.last_mut().unwrap() = "30";
        let resumed = cli.json(&settled_args);
        assert_eq!(resumed["status"]["disposition"], "complete");
    }
    assert_eq!(native_calls(), native_before);

    // A one-click import uses the durable lifecycle plan for both native
    // and explicitly selected managed stages. Reopen through the CLI without
    // the source file and verify the accepted stages do not repeat provider work.
    let lifecycle_rel = "lifecycle-managed.rel";
    let lifecycle_phy = "lifecycle-managed.phy";
    cli.json(&["rel", "create", lifecycle_rel]);
    cli.json(&["phy", "create", lifecycle_phy]);
    let (ok, output) = cli
        .execute(
            &[
                "rel",
                "import",
                lifecycle_rel,
                "--source",
                input,
                "--format",
                "chatgpt",
                "--process",
                "--managed",
                "--wait-seconds",
                "1",
                "--phy",
                lifecycle_phy,
                "--profile-dir",
                profile,
                "--config",
                config,
            ],
            b"",
        )
        .unwrap();
    assert!(
        !ok,
        "a one-second whole-managed budget must not report success"
    );
    let lifecycle: Value = serde_json::from_str(&output).unwrap();
    assert_eq!(lifecycle["processing"]["status"]["disposition"], "deferred");
    assert_eq!(
        lifecycle["processing"]["status"]["diagnostic_code"],
        "managed_work_wait_elapsed"
    );
    assert_eq!(lifecycle["processing"]["report"]["state"], "ready");
    let lifecycle_id = lifecycle["import_id"].as_str().unwrap();
    let finish = cli.json(&[
        "rel",
        "work",
        "lifecycle",
        lifecycle_rel,
        "--import",
        lifecycle_id,
        "--managed",
        "--phy",
        lifecycle_phy,
        "--profile-dir",
        profile,
        "--config",
        config,
        "--wait-seconds",
        "30",
    ]);
    assert_eq!(finish["status"]["disposition"], "complete");
    let audit = cli.json(&[
        "rel",
        "managed",
        "status",
        lifecycle_rel,
        "--phy",
        lifecycle_phy,
    ]);
    assert_eq!(audit["durable"]["rel_ego_current"], true);
    assert_eq!(audit["durable"]["phy_ego_current"], true);
    // Later source work makes the current summary stale but does not undo this
    // completed import receipt or cause its managed phases to repeat.
    cli.json(&[
        "rel",
        "memory",
        "add",
        lifecycle_rel,
        "--title",
        "Later project fact",
        "--content",
        "A later fact belongs to the next import.",
        "--category",
        "project",
        "--type",
        "fact",
    ]);
    let changed = cli.json(&[
        "rel",
        "managed",
        "status",
        lifecycle_rel,
        "--phy",
        lifecycle_phy,
    ]);
    assert_eq!(changed["durable"]["rel_ego_current"], false);
    let before_resume = provider.requests.load(Ordering::Relaxed);
    let reopened = cli.json(&[
        "rel",
        "work",
        "lifecycle",
        lifecycle_rel,
        "--import",
        lifecycle_id,
        "--managed",
        "--phy",
        lifecycle_phy,
        "--profile-dir",
        profile,
        "--config",
        config,
    ]);
    assert_eq!(reopened["status"]["disposition"], "complete");
    assert_eq!(provider.requests.load(Ordering::Relaxed), before_resume);
    let next_input = "lifecycle-second-import.json";
    let next = fs::read_to_string(input)
        .unwrap()
        .replace("managed-chat", "managed-chat-second");
    fs::write(next_input, next).unwrap();
    let second = cli.json(&[
        "rel",
        "import",
        lifecycle_rel,
        "--source",
        next_input,
        "--format",
        "chatgpt",
        "--process",
        "--managed",
        "--phy",
        lifecycle_phy,
        "--profile-dir",
        profile,
        "--config",
        config,
    ]);
    assert_eq!(second["processing"]["status"]["disposition"], "complete");
    let second_audit = cli.json(&[
        "rel",
        "managed",
        "status",
        lifecycle_rel,
        "--phy",
        lifecycle_phy,
    ]);
    assert_eq!(second_audit["durable"]["rel_ego_current"], true);
    assert_eq!(second_audit["durable"]["phy_ego_current"], true);
    assert!(
        second_audit["durable"]["rel_ego_revision"]
            .as_u64()
            .unwrap()
            > audit["durable"]["rel_ego_revision"].as_u64().unwrap()
    );
    // Complete native import first, keep a restored copy with identical
    // conversation/Memory and semantic clocks but no audit-only checkpoint.
    let restored_rel = "restored-managed.rel";
    let restored_phy = "restored-managed.phy";
    cli.json(&["rel", "create", restored_rel]);
    cli.json(&["phy", "create", restored_phy]);
    let restored_import = cli.json(&[
        "rel",
        "import",
        restored_rel,
        "--source",
        input,
        "--format",
        "chatgpt",
    ]);
    let restored_id = restored_import["import_id"].as_str().unwrap();
    assert_eq!(
        cli.json(&[
            "rel",
            "process",
            restored_rel,
            "--config",
            config,
            "--until",
            "ready",
            "--import",
            restored_id,
            "--phy",
            restored_phy,
            "--max-episodes",
            "1"
        ])["ok"],
        true
    );
    let rel_before_audit = fs::read(restored_rel).unwrap();
    let phy_before_audit = fs::read(restored_phy).unwrap();
    let lifecycle_args = [
        "rel",
        "work",
        "lifecycle",
        restored_rel,
        "--import",
        restored_id,
        "--managed",
        "--phy",
        restored_phy,
        "--profile-dir",
        profile,
        "--config",
        config,
    ];
    assert_eq!(
        cli.json(&lifecycle_args)["status"]["disposition"],
        "complete"
    );
    let rel_after_audit = fs::read(restored_rel).unwrap();
    let phy_after_audit = fs::read(restored_phy).unwrap();
    fs::write(restored_rel, &rel_before_audit).unwrap();
    assert!(
        cli.execute(&lifecycle_args, b"").is_err(),
        "restored REL missing original audit receipt"
    );
    fs::write(restored_rel, &rel_after_audit).unwrap();
    fs::write(restored_phy, &phy_before_audit).unwrap();
    assert!(
        cli.execute(&lifecycle_args, b"").is_err(),
        "restored PHY missing original audit receipt"
    );
    fs::write(restored_phy, &phy_after_audit).unwrap();
    assert_eq!(
        cli.json(&lifecycle_args)["status"]["disposition"],
        "complete"
    );
    let separate_rel = "separate-managed.rel";
    let separate_phy = "separate-managed.phy";
    cli.json(&["rel", "create", separate_rel]);
    cli.json(&["phy", "create", separate_phy]);
    let perception = cli.json(&[
        "rel",
        "perception",
        "run",
        separate_rel,
        "--phy",
        separate_phy,
        "--config",
        config,
        "--wait-seconds",
        "30",
    ]);
    assert_eq!(perception["status"], "quiescent");
    assert_eq!(
        perception["durable"]["rel_perception"]["bootstrap_complete"],
        true
    );
    assert_eq!(
        perception["durable"]["phy_perception"]["bootstrap_complete"],
        true
    );
    assert!(perception["durable"]["rel_ego_revision"].is_null());
    assert!(perception["durable"]["phy_ego_revision"].is_null());
    let ego = cli.json(&[
        "rel",
        "ego",
        "run",
        separate_rel,
        "--phy",
        separate_phy,
        "--profile-dir",
        profile,
        "--config",
        config,
        "--wait-seconds",
        "30",
    ]);
    assert_eq!(ego["status"], "quiescent");
    assert_eq!(ego["durable"]["rel_ego_current"], true);
    assert_eq!(ego["durable"]["phy_ego_current"], true);
    assert_eq!(
        cli.json(&["rel", "ego", "status", separate_rel, "--phy", separate_phy])["durable"],
        ego["durable"]
    );
}
