use reliquary_memory::{
    Gateway, HostCredentialBinding, OwnerGrant, Phylactery, Rel, RewritePolicy,
    TrustedHostAdmission,
};
use serde_json::Value;
use std::{
    fs,
    io::Write,
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicU64, Ordering},
};

static NEXT: AtomicU64 = AtomicU64::new(1);
struct Temp(PathBuf);
impl Temp {
    fn new(tag: &str) -> Self {
        let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join(".test-tmp")
            .join(format!(
                "cli-{tag}-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }
}
impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn command(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_reliquary"))
        .args(args)
        .output()
        .unwrap()
}

fn passphrase_command(args: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_reliquary"))
        .args(args)
        .arg("--stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(input).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn policy_preview_apply_rollback_and_effective_owner_are_offline() {
    let dir = Temp::new("policy");
    let config = dir.path("policy.cfg");
    let input = dir.path("draft.json");
    let id = "01010101010101010101010101010101";
    fs::write(&input,serde_json::to_vec(&serde_json::json!({"format_version":1,"owners":{(id):{"systems":{"dream":{"workers":2}}}}})).unwrap()).unwrap();
    let run = |args: &[&str]| {
        let mut argv = vec!["--config", config.to_str().unwrap(), "config"];
        argv.extend_from_slice(args);
        let output = command(&argv);
        assert!(
            output.status.success(),
            "{:?} {} {}",
            args,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let file = input.to_str().unwrap();
    let report = run(&["preview", "--file", file, "--owner", id]);
    assert_eq!(report["after"]["systems"]["dream"]["workers"], 2);
    assert!(!config.exists());
    let digest = report["digest"].as_str().unwrap();
    let apply = [
        "apply",
        "--file",
        file,
        "--digest",
        digest,
        "--expected-revision",
        "0",
        "--request-id",
        "test",
    ];
    assert_eq!(run(&apply)["revision"], 1);
    assert_eq!(run(&apply)["revision"], 1);
    assert_eq!(
        run(&["show", "--effective"])["systems"]["dream"]["workers"],
        8
    );
    assert_eq!(
        run(&["explain", "dream", "--owner", id])["settings"]["workers"],
        2
    );
    assert_eq!(run(&["export"])["owners"], serde_json::json!({}));
    let undo = run(&["diff", "--revision", "0"]);
    assert_eq!(
        run(&[
            "rollback",
            "--revision",
            "0",
            "--digest",
            undo["digest"].as_str().unwrap(),
            "--expected-revision",
            "1",
            "--request-id",
            "undo"
        ])["revision"],
        2
    );
    assert_eq!(run(&["history"])["history"].as_array().unwrap().len(), 2);
    let fork = run(&[
        "contract",
        "fork",
        "dream.verify",
        "--id",
        "links",
        "--revision",
        "2",
    ]);
    fs::write(&input, serde_json::to_vec(&fork).unwrap()).unwrap();
    assert_eq!(
        run(&["contract", "validate", "--file", file])["valid"],
        true
    );
}

#[test]
fn help_has_explicit_owner_families_and_rejects_legacy_aliases() {
    let help = command(&["--help"]);
    assert!(help.status.success());
    let text = String::from_utf8(help.stdout).unwrap();
    assert!(text.contains("reliquary rel"));
    assert!(text.contains("reliquary phy"));
    assert!(command(&["cva", "info", "missing"]).status.code().unwrap() != 0);
    assert!(command(&["phy", "info", "missing"]).status.code().unwrap() != 0);
}

#[test]
fn archive_index_reports_empty_active_generations_without_writes() {
    let temp = Temp::new("archive-index");
    let path = temp.path("project.rel");
    Rel::create(&path).unwrap();
    let before = fs::read(&path).unwrap();
    let args_path = path.to_str().unwrap();
    let indexed = command(&["rel", "archive", "index", args_path]);
    assert!(indexed.status.success(), "{:?}", indexed.stderr);
    let indexed: Value = serde_json::from_slice(&indexed.stdout).unwrap();
    assert_eq!(indexed["operation"], "archive_index");
    assert_eq!(indexed["indexes"], serde_json::json!([]));
    let status = command(&["rel", "archive", "status", args_path]);
    assert!(status.status.success(), "{:?}", status.stderr);
    let status: Value = serde_json::from_slice(&status.stdout).unwrap();
    assert_eq!(status["operation"], "archive_status");
    assert_eq!(status["generations"], serde_json::json!([]));
    assert!(
        !command(&["rel", "archive", "index", args_path, "--unexpected"])
            .status
            .success()
    );
    assert_eq!(fs::read(&path).unwrap(), before);
}

#[test]
fn phy_create_verify_and_history_reopen_without_changing_bytes() {
    let temp = Temp::new("phy");
    let path = temp.path("user.phy");
    let path = path.to_str().unwrap();
    let created = command(&["phy", "create", path]);
    assert!(created.status.success(), "{:?}", created.stderr);
    let created: Value = serde_json::from_slice(&created.stdout).unwrap();
    assert_eq!(created["owner"]["kind"], "phylactery");
    assert_eq!(created["owner"]["format"], "2.1");
    let before = fs::read(path).unwrap();
    let verified = command(&["phy", "verify", path]);
    assert!(verified.status.success(), "{:?}", verified.stderr);
    let verified: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(verified["owner"], created["owner"]);
    assert_eq!(verified["verified"], true);
    assert!(
        command(&["phy", "memory", "history", path, &"0".repeat(64)])
            .status
            .success()
    );
    assert!(!command(&["phy", "create", path]).status.success());
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn rel_memory_inspection_matches_the_created_revision_and_is_read_only() {
    let temp = Temp::new("memory-inspection");
    let path = temp.path("project.rel");
    let path = path.to_str().unwrap();
    assert!(command(&["rel", "create", path]).status.success());
    let added = command(&[
        "rel",
        "memory",
        "add",
        path,
        "--title",
        "Collision geometry",
        "--content",
        "The server uses convex hulls.",
        "--category",
        "project",
        "--type",
        "fact",
    ]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    let memory = &added["memory"];
    let id = memory["id"].as_str().unwrap();
    let before = fs::read(path).unwrap();
    let listed = command(&["rel", "memory", "list", path, "--limit", "1"]);
    assert!(listed.status.success());
    let listed: Value = serde_json::from_slice(&listed.stdout).unwrap();
    assert_eq!(&listed["page"]["items"][0]["value"], memory);
    let found = command(&["rel", "memory", "get", path, id]);
    assert!(found.status.success());
    let found: Value = serde_json::from_slice(&found.stdout).unwrap();
    assert_eq!(&found["memory"], memory);
    assert!(
        !command(&[
            "rel",
            "memory",
            "get",
            path,
            &format!("aé{}", "0".repeat(61))
        ])
        .status
        .success()
    );
    assert_eq!(fs::read(path).unwrap(), before);

    let encrypted = temp.path("portable.rel");
    let encrypted = encrypted.to_str().unwrap();
    let passphrase = b"local portable test phrase\n";
    let output = passphrase_command(&["rel", "encrypt", path, encrypted], passphrase);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(fs::read(path).unwrap(), before);
    let locked = command(&["rel", "info", encrypted]);
    let locked: Value = serde_json::from_slice(&locked.stdout).unwrap();
    assert_eq!(locked["status"], "locked");
    assert!(locked["protection"].get("governing_profile_id").is_none());
    assert!(
        !passphrase_command(&["rel", "verify", encrypted], b"wrong phrase\n")
            .status
            .success()
    );
    let verified = passphrase_command(&["rel", "verify", encrypted], passphrase);
    assert!(
        verified.status.success(),
        "{}",
        String::from_utf8_lossy(&verified.stderr)
    );
    let verified: Value = serde_json::from_slice(&verified.stdout).unwrap();
    assert_eq!(verified["owner"]["memory_count"], 1);
    assert_eq!(
        verified["owner"]["owner_id"],
        locked["protection"]["owner_id"]
    );

    // Non-terminal secret prompts must fail cleanly without touching stdout (preserving JSON/MCP framing).
    let prompted = Command::new(env!("CARGO_BIN_EXE_reliquary"))
        .args(["rel", "verify", encrypted])
        .stdin(Stdio::null())
        .output()
        .unwrap();
    assert!(!prompted.status.success());
    assert!(
        prompted.stdout.is_empty(),
        "unexpected stdout bytes during non-terminal passphrase prompt: {:?}",
        String::from_utf8_lossy(&prompted.stdout)
    );
    let err: Value = serde_json::from_slice(&prompted.stderr).unwrap();
    assert!(err["error"]["message"].as_str().is_some());
}

#[test]
fn create_info_verify_are_json_and_wrong_kind_fails() {
    let temp = Temp::new("owner");
    let rel = temp.path("owner.rel");
    let path = rel.to_str().unwrap();
    let created = command(&["rel", "create", path]);
    assert!(created.status.success());
    let value: Value = serde_json::from_slice(&created.stdout).unwrap();
    assert_eq!(value["owner"]["format"], "2.2");
    assert_eq!(value["owner"]["scope"], "unspecified");
    assert_eq!(value["owner"]["owner_id"].as_str().unwrap().len(), 32);
    let before = fs::read(&rel).unwrap();
    assert!(!command(&["rel", "create", path]).status.success());
    for action in ["info", "verify"] {
        let reopened = command(&["rel", action, path]);
        assert!(reopened.status.success());
        let reopened: Value = serde_json::from_slice(&reopened.stdout).unwrap();
        assert_eq!(reopened["owner"], value["owner"]);
    }
    assert_eq!(fs::read(&rel).unwrap(), before);
    let phy = temp.path("owner.phy");
    Phylactery::create(&phy).unwrap();
    let wrong_kind = command(&["rel", "verify", phy.to_str().unwrap()]);
    assert!(!wrong_kind.status.success());
    assert!(wrong_kind.stdout.is_empty());
    let error: Value = serde_json::from_slice(&wrong_kind.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "wrong_format");
    assert!(error["error"]["message"].is_string());
    assert_eq!(error["error"]["diagnostic"]["code"], "wrong_format");
    assert_eq!(
        error["error"]["diagnostic"]["operation_ref"]
            .as_str()
            .unwrap()
            .len(),
        32
    );

    let portable = temp.path("portable.rel");
    let portable = portable.to_str().unwrap();
    let secret = b"local encrypted owner fixture\n";
    let created = passphrase_command(&["rel", "create", portable, "--passphrase"], secret);
    assert!(
        created.status.success(),
        "{}",
        String::from_utf8_lossy(&created.stderr)
    );
    let created: Value = serde_json::from_slice(&created.stdout).unwrap();
    {
        let gateway = Gateway::new();
        let owner = gateway
            .mount_rel_with_passphrase(portable, "local encrypted owner fixture", true, None)
            .unwrap();
        let token = "portable-owner-local-fixture-0000000000000000";
        let (admission, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
            "fixture",
            token,
            [OwnerGrant::ManageRel(owner)],
        )])
        .install(&gateway)
        .unwrap();
        admission
            .authenticate(token)
            .unwrap()
            .workspace_management(owner)
            .unwrap()
            .create_memory(
                "Portable write".into(),
                "This note survives an owner-local encrypted reopen.".into(),
                "fact".into(),
                "note".into(),
                42,
            )
            .unwrap();
    }
    let opened = passphrase_command(&["rel", "info", portable, "--unlock"], secret);
    assert!(
        opened.status.success(),
        "{}",
        String::from_utf8_lossy(&opened.stderr)
    );
    let opened: Value = serde_json::from_slice(&opened.stdout).unwrap();
    assert_eq!(opened["owner"]["owner_id"], created["owner"]["owner_id"]);
    assert_eq!(opened["owner"]["memory_count"], 1);

    let before_torn_append = fs::read(portable).unwrap();
    fs::OpenOptions::new()
        .append(true)
        .open(portable)
        .unwrap()
        .write_all(&[1, 2, 3])
        .unwrap();
    let repaired = passphrase_command(&["rel", "repair-tail", portable], secret);
    assert!(
        repaired.status.success(),
        "{}",
        String::from_utf8_lossy(&repaired.stderr)
    );
    let repaired: Value = serde_json::from_slice(&repaired.stdout).unwrap();
    assert_eq!(repaired["changed"], true);
    assert_eq!(fs::read(portable).unwrap(), before_torn_append);
}

#[test]
fn rewrite_dry_run_never_creates_destination() {
    let temp = Temp::new("dry-run");
    let source = temp.path("source.rel");
    let output = temp.path("output.rel");
    let policy = temp.path("policy.json");
    Rel::create(&source).unwrap();
    fs::write(
        &policy,
        serde_json::to_vec(&RewritePolicy::default()).unwrap(),
    )
    .unwrap();
    let before = fs::read(&source).unwrap();
    let result = command(&[
        "rel",
        "rewrite",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "--policy",
        policy.to_str().unwrap(),
        "--dry-run",
    ]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    assert!(!output.exists());
    assert_eq!(fs::read(source).unwrap(), before);
}
#[test]
fn unknown_and_duplicate_options_refuse_without_publication() {
    let temp = Temp::new("options");
    let source = temp.path("source.rel");
    let forbidden = temp.path("should-not-exist.rel");
    Rel::create(&source).unwrap();
    let original = fs::read(&source).unwrap();
    let retired = command(&[
        "rel",
        "create",
        forbidden.to_str().unwrap(),
        "--scope",
        "project",
    ]);
    assert!(!retired.status.success());
    let error: Value = serde_json::from_slice(&retired.stderr).unwrap();
    assert_eq!(error["error"]["kind"], "invalid_input");
    assert_eq!(
        error["error"]["message"],
        "unexpected CLI argument: --scope"
    );
    assert!(!forbidden.exists());

    for args in [
        vec![
            "rel",
            "create",
            forbidden.to_str().unwrap(),
            "--unexpected",
            "yes",
        ],
        vec![
            "rel",
            "history",
            "archive",
            source.to_str().unwrap(),
            "--limit",
            "1",
            "--limit",
            "2",
        ],
        vec![
            "rel",
            "history",
            "archive",
            source.to_str().unwrap(),
            "--silent",
            "true",
        ],
        vec![
            "rel",
            "history",
            "memory",
            source.to_str().unwrap(),
            &"f".repeat(64),
            "--unknown",
            "yes",
        ],
        vec![
            "rel",
            "rewrite",
            source.to_str().unwrap(),
            forbidden.to_str().unwrap(),
            "--dry-run",
        ],
    ] {
        let result = command(&args);
        assert!(!result.status.success(), "unexpected success: {args:?}");
        assert!(!forbidden.exists());
        assert_eq!(fs::read(&source).unwrap(), original);
    }
}

#[test]
fn rewrite_rejects_unsupported_selection_override_without_creating_output() {
    let temp = Temp::new("override");
    let source = temp.path("source.rel");
    let output = temp.path("output.rel");
    let policy = temp.path("policy.json");
    Rel::create(&source).unwrap();
    fs::write(
        &policy,
        serde_json::to_vec(&RewritePolicy::default()).unwrap(),
    )
    .unwrap();
    let source_bytes = fs::read(&source).unwrap();
    let invalid_id = "a".repeat(64);
    let result = command(&[
        "rel",
        "rewrite",
        source.to_str().unwrap(),
        output.to_str().unwrap(),
        "--policy",
        policy.to_str().unwrap(),
        "--include-memory",
        &invalid_id,
        "--dry-run",
    ]);
    assert!(
        !result.status.success(),
        "unknown explicitly included Memory must reject"
    );
    assert!(!output.exists());
    assert_eq!(fs::read(&source).unwrap(), source_bytes);
}
#[test]
fn reconcile_cli_preserves_both_inputs_and_refuses_collision() {
    let temp = Temp::new("reconcile");
    let left = temp.path("left.rel");
    let right = temp.path("right.rel");
    let output = temp.path("merged.rel");
    Rel::create(&left).unwrap();
    let left_bytes = fs::read(&left).unwrap();
    fs::copy(&left, &right).unwrap();
    let args = [
        "rel",
        "reconcile",
        left.to_str().unwrap(),
        right.to_str().unwrap(),
        output.to_str().unwrap(),
    ];
    let result = command(&args);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["operation"], "reconcile");
    assert_eq!(fs::read(&left).unwrap(), left_bytes);
    assert_eq!(fs::read(&right).unwrap(), left_bytes);
    assert_eq!(fs::read(&output).unwrap(), left_bytes);
    assert!(!command(&args).status.success());
    assert_eq!(fs::read(&output).unwrap(), left_bytes);
}

#[test]
fn history_proof_cli_is_read_only() {
    let temp = Temp::new("history");
    let source = temp.path("owner.rel");
    Rel::create(&source).unwrap();
    let before = fs::read(&source).unwrap();
    let result = command(&["rel", "history", "proof", source.to_str().unwrap()]);
    assert!(
        result.status.success(),
        "{}",
        String::from_utf8_lossy(&result.stderr)
    );
    let report: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(report["operation"], "history_proof");
    assert!(report["proof"]["digest"].as_str().is_some());
    assert_eq!(fs::read(&source).unwrap(), before);
}

#[test]
fn import_stages_exact_transcript_and_resumes_without_appending() {
    let temp = Temp::new("import");
    let rel = temp.path("project.rel");
    let source = temp.path("conversations.json");
    let rel = rel.to_str().unwrap();
    let source = source.to_str().unwrap();
    assert!(command(&["rel", "create", rel]).status.success());
    fs::write(source, br#"[{"id":"chat","title":"Project source","current_node":"answer","mapping":{
        "root":{"id":"root","parent":null,"children":["question"],"message":null},
        "question":{"id":"question","parent":"root","children":["answer"],"message":{"id":"user-msg","author":{"role":"user"},"create_time":1000,"content":{"content_type":"text","parts":["Use convex hulls."]}}},
        "answer":{"id":"answer","parent":"question","children":[],"message":{"id":"assistant-msg","author":{"role":"assistant"},"create_time":1001,"content":{"content_type":"text","parts":["Understood."]}}}
    }}]"#).unwrap();
    let args = [
        "rel", "import", rel, "--source", source, "--format", "chatgpt",
    ];
    let first = command(&args);
    assert!(
        first.status.success(),
        "{}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first: Value = serde_json::from_slice(&first.stdout).unwrap();
    assert_eq!(first["coverage"]["turns"], 2);
    let before = fs::read(rel).unwrap();
    let second = command(&args);
    assert!(
        second.status.success(),
        "{}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second: Value = serde_json::from_slice(&second.stdout).unwrap();
    assert_eq!(first["import_id"], second["import_id"]);
    let archive = command(&["rel", "archive", "conversations", rel]);
    let archive: Value = serde_json::from_slice(&archive.stdout).unwrap();
    let conversation = &archive["page"]["items"][0]["value"];
    let transcript = command(&[
        "rel",
        "archive",
        "show",
        rel,
        conversation["conversation_id"].as_str().unwrap(),
        conversation["branch"]["leaf_node_id"].as_str().unwrap(),
    ]);
    assert!(
        transcript.status.success(),
        "{}",
        String::from_utf8_lossy(&transcript.stderr)
    );
    let transcript: Value = serde_json::from_slice(&transcript.stdout).unwrap();
    assert_eq!(
        transcript["page"]["items"][0]["value"]["content"],
        "Use convex hulls."
    );
    assert_eq!(
        transcript["page"]["items"][0]["value"]["timestamp_ns"],
        1_000_000_000_000i64
    );
    let status = command(&[
        "rel",
        "work",
        "status",
        rel,
        "--import",
        first["import_id"].as_str().unwrap(),
    ]);
    assert!(status.status.success());
    assert_eq!(fs::read(rel).unwrap(), before);
    fs::write(source, b"[] trailing garbage").unwrap();
    assert!(!command(&args).status.success());
    assert_eq!(fs::read(rel).unwrap(), before);
}

#[test]
fn archive_search_scope_accepts_only_hybrid_mode() {
    for (scope, mode, message) in [
        ("other", "hybrid", "--scope must be memory or archive"),
        (
            "archive",
            "lexical",
            "--scope archive requires --mode hybrid",
        ),
        (
            "archive",
            "semantic",
            "--scope archive requires --mode hybrid",
        ),
    ] {
        let result = command(&[
            "rel",
            "search",
            "unused.rel",
            "--query",
            "quasar",
            "--mode",
            mode,
            "--scope",
            scope,
        ]);
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains(message));
    }
}

#[test]
fn lexical_search_and_script_inspection_leave_owner_bytes_unchanged() {
    let temp = Temp::new("interact");
    let command = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_reliquary"))
            .current_dir(&temp.0)
            .args(args)
            .output()
            .unwrap()
    };
    let path = temp.path("project.rel");
    let script = temp.path("requests.jsonl");
    let path = path.to_str().unwrap();
    assert!(command(&["rel", "create", path]).status.success());
    let added = command(&[
        "rel",
        "memory",
        "add",
        path,
        "--title",
        "Collision geometry",
        "--content",
        "The server uses convex hulls.",
        "--category",
        "project",
        "--type",
        "fact",
    ]);
    assert!(added.status.success());
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    let id = added["memory"]["id"].as_str().unwrap();
    let before = fs::read(path).unwrap();
    assert!(
        command(&[
            "rel",
            "search",
            path,
            "--query",
            "convex hulls",
            "--mode",
            "lexical"
        ])
        .status
        .success()
    );
    assert!(
        !command(&[
            "rel",
            "search",
            path,
            "--query",
            "convex hulls",
            "--mode",
            "semantic"
        ])
        .status
        .success()
    );
    let rows = [
        serde_json::json!({"request_id":"status","command":"status"}),
        serde_json::json!({"request_id":"show","command":"show","memory_id":id}),
        serde_json::json!({"request_id":"reset","command":"new-turn"}),
        serde_json::json!({"request_id":"query","command":"query","text":"convex hulls"}),
        serde_json::json!({"request_id":"quit","command":"quit"}),
    ]
    .map(|row| row.to_string())
    .join("\n");
    fs::write(&script, rows).unwrap();
    let result = command(&[
        "rel",
        "interact",
        path,
        "--commands",
        script.to_str().unwrap(),
    ]);
    assert!(!result.status.success());
    let replies = String::from_utf8(result.stdout)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(replies.len(), 5);
    assert_eq!(replies[0]["result"]["active_query"], false);
    assert_eq!(replies[1]["request_id"], "show");
    assert_eq!(replies[2]["result"]["turn"], 2);
    assert_eq!(replies[3]["error"]["kind"], "unavailable");
    assert_eq!(replies[4]["request_id"], "quit");
    assert_eq!(fs::read(path).unwrap(), before);
}

#[test]
fn temporal_search_flags_require_complete_valid_window_before_opening_owner() {
    let cases: &[&[&str]] = &[
        &[
            "rel",
            "search",
            "missing.rel",
            "--query",
            "x",
            "--mode",
            "lexical",
            "--time-basis",
            "source",
        ],
        &[
            "rel",
            "search",
            "missing.rel",
            "--query",
            "x",
            "--mode",
            "lexical",
            "--from",
            "2026-11-20T00:00:00Z",
            "--before",
            "2026-11-21T00:00:00Z",
        ],
        &[
            "rel",
            "search",
            "missing.rel",
            "--query",
            "x",
            "--mode",
            "lexical",
            "--time-basis",
            "future",
            "--from",
            "2026-11-20T00:00:00Z",
            "--before",
            "2026-11-21T00:00:00Z",
        ],
        &[
            "rel",
            "search",
            "missing.rel",
            "--query",
            "x",
            "--mode",
            "lexical",
            "--time-basis",
            "source",
            "--from",
            "2026-11-20T00:00:00",
            "--before",
            "2026-11-21T00:00:00Z",
        ],
        &[
            "rel",
            "query",
            "missing.rel",
            "--query",
            "x",
            "--time-basis",
            "mentioned",
            "--from",
            "2026-11-21T00:00:00Z",
            "--before",
            "2026-11-20T00:00:00Z",
        ],
    ];
    for args in cases {
        let result = command(args);
        assert!(!result.status.success(), "{args:?}");
        let error: Value = serde_json::from_slice(&result.stderr).unwrap();
        assert_eq!(error["error"]["kind"], "invalid_input", "{args:?}");
    }
}

#[test]
fn temporal_archive_flags_are_rejected_for_non_hybrid_mode_before_open() {
    let result = command(&[
        "rel",
        "search",
        "missing.rel",
        "--query",
        "x",
        "--mode",
        "lexical",
        "--scope",
        "archive",
        "--time-basis",
        "source",
        "--from",
        "2026-11-20T00:00:00-08:00",
        "--before",
        "2026-11-21T00:00:00-08:00",
    ]);
    assert!(!result.status.success());
    let error: Value = serde_json::from_slice(&result.stderr).unwrap();
    assert!(
        error["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--scope archive requires --mode hybrid")
    );
}

#[test]
fn option_values_starting_with_dash_and_json_literal_are_preserved() {
    let temp = Temp::new("dash-values");
    let path = temp.path("project.rel");
    let path = path.to_str().unwrap();
    assert!(command(&["rel", "create", path]).status.success());

    let added = command(&[
        "rel",
        "memory",
        "add",
        path,
        "--title",
        "-10 degree threshold",
        "--content",
        "--json",
        "--category",
        "project",
        "--type",
        "fact",
    ]);
    assert!(
        added.status.success(),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added: Value = serde_json::from_slice(&added.stdout).unwrap();
    assert_eq!(added["memory"]["title"], "-10 degree threshold");
    assert_eq!(added["memory"]["content"], "--json");

    let bad_reclaim = command(&["rel", "reclaim", "--bad", path]);
    assert!(!bad_reclaim.status.success());
    let err: Value = serde_json::from_slice(&bad_reclaim.stderr).unwrap();
    assert_eq!(err["error"]["kind"], "invalid_input");
}

#[test]
fn mem0_foreign_staging_preserves_native_owners_and_refuses_direct_apply() {
    let temp = Temp::new("mem0-stage-copies");
    let rel = temp.path("original.rel");
    let phy = temp.path("original.phy");
    let staged_rel = temp.path("staged.rel");
    let staged_phy = temp.path("staged.phy");
    let source = temp.path("source.json");
    let mapping = temp.path("mapping.json");
    Rel::create(&rel).unwrap();
    Phylactery::create(&phy).unwrap();
    fs::write(&source,serde_json::to_vec(&serde_json::json!({"results":[
        {"id":"a","memory":"The workshop has a blue door.","agent_id":"workshop","categories":["project","constraints"],"created_at":"2025-02-01T12:00:00Z"},
        {"id":"b","memory":"I like tea.","user_id":"chosen-user","categories":["food_preferences","health"],"created_at":"2025-02-01T12:00:00Z"}
    ]})).unwrap()).unwrap();
    fs::write(&mapping,serde_json::to_vec(&serde_json::json!({"source_namespace":"synthetic","source_flavor":"oss_v3","project_memory_ids":["a"],"private_user_id":"chosen-user"})).unwrap()).unwrap();
    let rel_before = fs::read(&rel).unwrap();
    let phy_before = fs::read(&phy).unwrap();
    let args = [
        "rel",
        "migrate",
        rel.to_str().unwrap(),
        "--format",
        "mem0",
        "--source",
        source.to_str().unwrap(),
        "--mapping",
        mapping.to_str().unwrap(),
        "--phy",
        phy.to_str().unwrap(),
    ];
    let refused = command(
        &[
            args.as_slice(),
            &[
                "--apply",
                "--staged",
                "--accept-linked-erasure-hold",
                "--as-of",
                "2026-12-30",
            ],
        ]
        .concat(),
    );
    assert!(!refused.status.success());
    assert_eq!(fs::read(&rel).unwrap(), rel_before);
    assert_eq!(fs::read(&phy).unwrap(), phy_before);
    let output = command(
        &[
            args.as_slice(),
            &[
                "--stage-rel",
                staged_rel.to_str().unwrap(),
                "--stage-phy",
                staged_phy.to_str().unwrap(),
            ],
        ]
        .concat(),
    );
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        serde_json::from_slice::<Value>(&output.stdout).unwrap()["mode"],
        "stage_copy"
    );
    assert!(
        reliquary_memory::is_foreign_staged_owner(&staged_rel, reliquary_memory::OwnerKind::Rel)
            .unwrap()
    );
    assert!(
        reliquary_memory::is_foreign_staged_owner(
            &staged_phy,
            reliquary_memory::OwnerKind::Phylactery
        )
        .unwrap()
    );
    assert_eq!(fs::read(&rel).unwrap(), rel_before);
    assert_eq!(fs::read(&phy).unwrap(), phy_before);
    let again = command(
        &[
            args.as_slice(),
            &[
                "--stage-rel",
                staged_rel.to_str().unwrap(),
                "--stage-phy",
                staged_phy.to_str().unwrap(),
            ],
        ]
        .concat(),
    );
    assert!(!again.status.success());
}

#[test]
fn mem0_migration_preview_classifications_and_private_routing() {
    let temp = Temp::new("mem0-migration");
    let rel = temp.path("project.rel");
    let phy = temp.path("personal.phy");
    let source = temp.path("source.json");
    let mapping = temp.path("mapping.json");
    Rel::create(&rel).unwrap();
    Phylactery::create(&phy).unwrap();
    let mut original = serde_json::json!({"results":[
        {"id":"shared-1","memory":"The workshop has a blue door.",
         "agent_id":"workshop","user_id":null,"run_id":"session-test","role":"assistant","attributed_to":"assistant",
         "created_at":"2025-02-01T12:00:00Z","updated_at":"2025-02-02T12:00:00Z",
         "categories":["project","constraints"],"metadata":{"source_message_id":"msg-1"},
         "embedding":[1.0,2.0]},
        {"id":"personal-1","memory":"My private favorite is tea.",
         "user_id":"selected-user","created_at":"2025-02-03T00:00:00Z",
         "categories":["health","food_preferences"],"metadata":{"scope":"private"}},
        {"id":"wrong-user","memory":"Another user's private details.",
         "user_id":"other-user","created_at":"2025-02-03T00:00:00Z"},
        {"id":"unknown","memory":"An unmapped record.","created_at":"2025-02-03T00:00:00Z"},
        {"id":"bad-time","memory":"Cannot infer a timestamp.","user_id":"selected-user"},
        {"id":"actor-private","memory":"User-attributed data.","attributed_to":"user","created_at":"2025-02-03T00:00:00Z"}
    ], "oss_entity_rows":[{"id":"blue","payload":{"data":"blue door","entity_type":"TOPIC","agent_id":"workshop","run_id":"session-test","linked_memory_ids":["shared-1"]}},{"id":"private-link","payload":{"data":"tea","entity_type":"TOPIC","user_id":"other-user","linked_memory_ids":["personal-1"]}}]});
    let first = original["results"][0].clone();
    original["results"].as_array_mut().unwrap().push(first);
    let source_bytes = serde_json::to_vec(&original).unwrap();
    fs::write(&source, &source_bytes).unwrap();
    fs::write(
        &mapping,
        serde_json::to_vec(&serde_json::json!({
            "source_namespace":"fixture-mem0",
            "source_flavor":"oss_v3",
            "private_user_id":"selected-user",
            "project_memory_ids":["shared-1","personal-1","wrong-user","actor-private"]
        }))
        .unwrap(),
    )
    .unwrap();

    let arguments = [
        "rel",
        "migrate",
        rel.to_str().unwrap(),
        "--format",
        "mem0",
        "--source",
        source.to_str().unwrap(),
        "--mapping",
        mapping.to_str().unwrap(),
        "--phy",
        phy.to_str().unwrap(),
    ];
    let run = |args: &[&str]| {
        let output = command(args);
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice::<Value>(&output.stdout).unwrap()
    };
    let rel_before = fs::read(&rel).unwrap();
    let phy_before = fs::read(&phy).unwrap();
    // A REL grant does not authorize the explicitly selected PHY or publication.
    {
        let gateway = Gateway::new();
        let rel_owner = gateway.mount_rel(&Rel::open(&rel).unwrap(), false).unwrap();
        let phy_owner = gateway
            .mount_phylactery(&Phylactery::open(&phy).unwrap(), false)
            .unwrap();
        let token = "mem0-migration-view-only-fixture-000";
        let (admission, _) = TrustedHostAdmission::new([HostCredentialBinding::new(
            "fixture",
            token,
            [OwnerGrant::ViewRel(rel_owner)],
        )])
        .install(&gateway)
        .unwrap();
        let instance = admission.authenticate(token).unwrap();
        let map_bytes = fs::read(&mapping).unwrap();
        assert!(
            instance
                .migrate_mem0(rel_owner, Some(phy_owner), &source_bytes, &map_bytes, false)
                .is_err()
        );
        assert!(
            instance
                .migrate_mem0(rel_owner, None, &source_bytes, &map_bytes, true)
                .is_err()
        );
    }
    let preview = run(&arguments);
    let report = &preview["result"];
    assert_eq!(report["source_count"], 7);
    assert_eq!(report["duplicate_source"], 1);
    assert_eq!(report["planned"], 2);
    assert_eq!(report["publication_blocked"], true);
    assert!(report["rel"]["proposed_cohort_id"].as_str().is_some());
    assert!(report["phy"]["proposed_cohort_id"].as_str().is_some());
    assert_eq!(
        report["records"][0]["classifications"]["category"],
        "constraint"
    );
    assert_eq!(
        report["records"][0]["classifications"]["memory_type"],
        "project"
    );
    assert!(report["records"][0]["classifications"]["authority_kind"].is_null());
    assert_eq!(
        report["records"][1]["classifications"]["memory_type"],
        "health"
    );
    assert_eq!(
        report["records"][1]["classifications"]["category"],
        "preference"
    );
    assert_eq!(
        report["records"][0]["entity_links"][0]["disposition"],
        "exact_span_needs_native_entity_reconciliation"
    );
    assert_eq!(
        report["records"][1]["entity_links"][0]["disposition"],
        "scope_conflict"
    );
    assert_eq!(report["unmapped"], 3);
    assert_eq!(report["unsupported"], 1);
    // Count source row occurrences, including the identical duplicate.
    assert_eq!(report["omitted_vectors"], 2);
    assert_eq!(report["records"][0]["destination"], "rel");
    assert_eq!(report["records"][1]["destination"], "phy");
    assert_eq!(report["records"][2]["status"], "unmapped");
    assert_eq!(fs::read(&rel).unwrap(), rel_before);
    assert_eq!(fs::read(&phy).unwrap(), phy_before);
    assert_eq!(fs::read(&source).unwrap(), source_bytes);

    let mut apply_args = arguments.to_vec();
    apply_args.push("--apply");
    let applied = command(&apply_args);
    assert!(!applied.status.success());
    assert_eq!(fs::read(&rel).unwrap(), rel_before);
    assert_eq!(fs::read(&phy).unwrap(), phy_before);
    let mut changed = original;
    changed["results"][0]["memory"] = serde_json::json!("A changed fact.");
    fs::write(&source, serde_json::to_vec(&changed).unwrap()).unwrap();
    let duplicate_conflict = command(&arguments);
    assert!(!duplicate_conflict.status.success());
    assert_eq!(fs::read(&rel).unwrap(), rel_before);
    assert_eq!(fs::read(&phy).unwrap(), phy_before);
}
