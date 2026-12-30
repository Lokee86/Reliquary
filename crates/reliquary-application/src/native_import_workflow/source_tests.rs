use super::*;
use reliquary_owner_session::RelWriter;
use std::{cell::Cell, fs, path::PathBuf};

#[test]
fn raw_branch_selection_resumes_after_interrupted_staging() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".test-tmp")
        .join(format!("oc03-raw-import-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("conversations.json");
    let rel = dir.join("owner.rel");
    fs::write(&path, r#"[{
        "id": "raw-conversation",
        "current_node": "main",
        "mapping": {
            "hidden": {"id":"hidden", "parent":"a", "children":["main","alternate"],
                "message":{"id":"hidden-message","channel":"analysis","author":{"role":"assistant"},
                    "create_time":2,"content":{"content_type":"text","parts":["private reasoning"]}}},
            "alternate": {"parent":"hidden", "children":[],
                "message":{"id":"alternate-message","author":{"role":"assistant"},"create_time":3,
                    "content":{"content_type":"text","parts":["alternate"]}}},
            "main": {"parent":"hidden", "children":["outside"],
                "message":{"id":"main-message","author":{"role":"assistant"},"create_time":3.000000001,
                    "content":{"content_type":"text","parts":["main"]}}},
            "a": {"parent":null, "children":["hidden"],
                "message":{"id":"user-message","author":{"role":"user"},"create_time":1,
                    "content":{"content_type":"multimodal_text","parts":["question",{"asset_pointer":"unused"}]}}},
            "outside": {"parent":"main", "children":[],
                "message":{"id":"outside-message","author":{"role":"assistant"},"create_time":4,
                    "content":{"content_type":"text","parts":["outside the half-open window"]}}}
        }
    }]"#).unwrap();
    let window =
        NativeImportWindow::from_rfc3339("1970-01-01T00:00:01Z", "1970-01-01T00:00:04Z").unwrap();
    let plan =
        || NativeImportPlan::from_path(&path, NativeImportFormat::ChatGpt, Some(window)).unwrap();
    let owner = [0x31; 16];
    let id = plan().import_id(owner);
    assert_eq!(plan().coverage().turns, 3);
    assert_eq!(plan().coverage().branches, 3);
    assert_eq!(plan().coverage().episodes, 2);
    assert_eq!(plan().coverage().omitted_hidden_messages, 1);
    assert_eq!(plan().coverage().omitted_outside_window, 1);
    assert_eq!(plan().coverage().omitted_asset_references, 1);
    assert_eq!(plan().coverage().remapped_parents, 2);
    {
        let mut writer = RelWriter::create_current_path(&rel, owner).unwrap();
        let calls = Cell::new(0);
        let interrupted = plan().stage(&mut writer, "authenticated", || {
            calls.set(calls.get() + 1);
            calls.get() <= 2
        });
        assert!(matches!(interrupted, Err(NativeImportStageError::Revoked)));
        assert_eq!(
            native_import_status(writer.read_session(), &id)
                .unwrap()
                .state,
            NativeImportState::Staging
        );
        assert_eq!(writer.read_session().rel_turn_count(), 1);
    }
    {
        let mut writer = RelWriter::open_path_current(&rel).unwrap();
        assert!(matches!(
            plan().stage(&mut writer, "different", || true),
            Err(NativeImportStageError::Conflict)
        ));
        let resumed = plan().stage(&mut writer, "authenticated", || true).unwrap();
        assert_eq!(resumed.import_id, id);
        assert_eq!(writer.read_session().rel_turn_count(), 3);
        assert_eq!(
            native_import_status(writer.read_session(), &id)
                .unwrap()
                .state,
            NativeImportState::Staged
        );
        let receipt = writer
            .read_session()
            .native_import_receipt(&plan().import_key)
            .unwrap()
            .unwrap();
        let sources = &receipt.conversations[0].messages;
        assert_eq!(sources[0].source_id, "user-message");
        assert_eq!(
            sources
                .iter()
                .find(|message| message.source_id == "main-message")
                .unwrap()
                .source_parent_id
                .as_deref(),
            Some("user-message")
        );
        let main = writer
            .read_session()
            .archive_node("raw-conversation", "main")
            .unwrap();
        assert_eq!(main.timestamp_ns, 3_000_000_001);
        assert_eq!(main.parent_id.as_deref(), Some("a"));
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn copied_echo_resumes_after_interrupted_staging() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".test-tmp")
        .join(format!("hermes-echo-recovery-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("owner.rel");
    let scope = HermesCopyScope::new("profile".into(), "session".into()).unwrap();
    let conversation = scope.conversation_id();
    let plan = || {
        NativeImportPlan::from_hermes_copy_with_echo(
            HermesCopiedSnapshot {
                scope: scope.clone(),
                branch_id: None,
                source_revision: None,
                messages: vec![HermesCopiedMessage {
                    message_uid: "reply".into(),
                    role: HermesCopiedRole::Assistant,
                    timestamp_ns: 1,
                    content: "accepted response".into(),
                    author: None,
                }],
            },
            [
                HermesCopiedEchoKind::ModelRoundStarted,
                HermesCopiedEchoKind::ModelRoundCompleted,
            ]
            .into_iter()
            .enumerate()
            .map(|(i, kind)| HermesCopiedEcho {
                message_uid: "reply".into(),
                sequence: i as u64,
                timestamp_ns: i as i64,
                model_round: 1,
                kind,
            })
            .collect(),
        )
        .unwrap()
    };
    let source = plan().source_sha256();
    {
        let mut writer = RelWriter::create_current_path(&path, [0x32; 16]).unwrap();
        let admission = Cell::new(0);
        let interrupted = plan().stage(&mut writer, "authenticated", || {
            admission.set(admission.get() + 1);
            admission.get() <= 3
        });
        assert!(matches!(interrupted, Err(NativeImportStageError::Revoked)));
        assert_eq!(
            writer
                .read_session()
                .echo_for_turn(&conversation, "reply")
                .unwrap()
                .len(),
            1
        );
        assert!(
            writer
                .read_session()
                .native_import_receipt(&source)
                .unwrap()
                .is_none()
        );
        assert!(
            read_hermes_copy_source(
                writer.read_session(),
                &scope,
                source,
                "reply",
                "reply",
                "authenticated",
            )
            .unwrap()
            .is_none()
        );
    }
    {
        let mut writer = RelWriter::open_path_current(&path).unwrap();
        let receipt = plan().stage(&mut writer, "authenticated", || true).unwrap();
        assert_eq!(receipt.episode_ids.len(), 1);
        let resumed = read_hermes_copy_source(
            writer.read_session(),
            &scope,
            source,
            "reply",
            "reply",
            "authenticated",
        )
        .unwrap()
        .unwrap();
        assert_eq!(resumed[0].echo.len(), 2);
        assert_eq!(resumed[0].echo[0].sequence, 0);
        assert_eq!(resumed[0].echo[1].sequence, 1);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn chatgpt_echo_stages_and_resumes_without_duplicating_archive_or_evidence() {
    use reliquary_owner_session::model::EchoEventKind;
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".test-tmp")
        .join(format!("chatgpt-echo-recovery-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("conversations.json");
    let rel = dir.join("owner.rel");
    fs::write(&path, r#"[{
        "id":"echo-conversation",
        "current_node":"final",
        "mapping":{
            "a":{"parent":null,"children":["thought"],"message":{
                "id":"user-id","author":{"role":"user"},"create_time":1,
                "content":{"content_type":"text","parts":["ask"]}}},
            "thought":{"parent":"a","children":["final","alternate"],"message":{
                "id":"summary-id","author":{"role":"assistant"},"channel":"analysis","create_time":2,
                "content":{"content_type":"thoughts","thoughts":[{"summary":"synthetic evidence"}]}}},
            "final":{"parent":"thought","children":["recap"],"message":{
                "id":"final-id","author":{"role":"assistant"},"create_time":3,
                "metadata":{"usage":{"input_tokens":10,"output_tokens":2,"unrelated":"ignored"}},
                "content":{"content_type":"text","parts":["final reply"]}}},
            "recap":{"parent":"final","children":[],"message":{
                "id":"recap-id","author":{"role":"assistant"},"channel":"analysis","create_time":4,
                "content":{"content_type":"reasoning_recap","content":"synthetic recap"}}},
            "alternate":{"parent":"thought","children":["hidden"],"message":{
                "id":"alternate-id","author":{"role":"assistant"},"create_time":3,
                "content":{"content_type":"text","parts":["alternate reply"]}}},
            "hidden":{"parent":"alternate","children":[],"message":{
                "id":"raw-analysis-id","author":{"role":"assistant"},"channel":"analysis","create_time":4,
                "content":{"content_type":"text","parts":["not a summary; never Echo"]}}},
            "orphan":{"parent":null,"children":[],"message":{
                "id":"orphan-id","author":{"role":"assistant"},"channel":"analysis","create_time":4,
                "content":{"content_type":"reasoning_recap","content":"unattached"}}},
            "missing-time":{"parent":null,"children":[],"message":{
                "id":"missing-time-id","author":{"role":"assistant"},"channel":"analysis",
                "content":{"content_type":"reasoning_recap","content":"unknown time"}}},
            "tool":{"parent":null,"children":[],"message":{
                "id":"tool-id","author":{"role":"tool"},"create_time":5,
                "content":{"content_type":"text","parts":["unsupported tool output"]}}}
        }
    }]"#).unwrap();
    let plan = || NativeImportPlan::from_path(&path, NativeImportFormat::ChatGpt, None).unwrap();
    let coverage = plan().coverage().clone();
    assert_eq!(coverage.turns, 3);
    assert_eq!(coverage.echo.found, 6);
    assert_eq!(coverage.echo.attachable, 3);
    assert_eq!(coverage.echo.unattachable, 1);
    assert_eq!(coverage.echo.missing_timestamp, 1);
    assert_eq!(coverage.echo.unsupported, 1);
    assert_eq!(coverage.echo.usage_records, 1);
    {
        let mut writer = RelWriter::create_current_path(&rel, [0x35; 16]).unwrap();
        let calls = Cell::new(0);
        let interrupted = plan().stage(&mut writer, "authenticated", || {
            calls.set(calls.get() + 1);
            // all Archive branch actions, followed by just one Echo frame
            calls.get() <= plan().turns.len() + 2
        });
        assert!(matches!(interrupted, Err(NativeImportStageError::Revoked)));
        assert_eq!(writer.read_session().rel_turn_count(), 3);
        assert_eq!(
            writer
                .read_session()
                .echo_for_conversation("echo-conversation")
                .unwrap()
                .len(),
            1
        );
        assert!(
            writer
                .read_session()
                .native_import_receipt(&plan().source_sha256())
                .unwrap()
                .is_none()
        );
    }
    {
        let mut writer = RelWriter::open_path_current(&rel).unwrap();
        let staged = plan().stage(&mut writer, "authenticated", || true).unwrap();
        assert_eq!(staged.turns_imported, 0);
        assert_eq!(staged.turns_already_present, 3);
        assert_eq!(staged.echo_imported, 2);
        assert_eq!(staged.echo_already_present, 1);
        let session = writer.read_session();
        let shared = session.echo_for_turn("echo-conversation", "a").unwrap();
        assert_eq!(shared.len(), 1);
        assert_eq!(shared[0].kind, EchoEventKind::ReasoningSummary);
        assert_eq!(
            shared[0].correlation_id.as_deref(),
            Some("chatgpt:summary-id")
        );
        assert_eq!(shared[0].timestamp_ns, 2_000_000_000);
        let final_events = session.echo_for_turn("echo-conversation", "final").unwrap();
        assert_eq!(final_events.len(), 2);
        assert_eq!(final_events[0].name.as_deref(), Some("chatgpt.token_usage"));
        assert_eq!(
            final_events[0].content,
            r#"{"usage":{"input_tokens":10,"output_tokens":2}}"#
        );
        assert_eq!(
            final_events[1].name.as_deref(),
            Some("chatgpt.reasoning_recap")
        );
        assert_eq!(session.rel_turn_count(), 3);
        assert!(
            session
                .echo_for_turn("echo-conversation", "alternate")
                .unwrap()
                .is_empty()
        );
    }
    {
        let mut writer = RelWriter::open_path_current(&rel).unwrap();
        let staged = plan().stage(&mut writer, "authenticated", || true).unwrap();
        assert!(staged.already_staged);
        assert_eq!(staged.turns_imported, 0);
        assert_eq!(staged.echo_imported, 0);
        assert_eq!(staged.echo_already_present, 3);
    }
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_chatgpt_text_receipt_recovers_exact_echo_suffix() {
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".test-tmp")
        .join(format!("chatgpt-legacy-echo-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("conversations.json");
    let rel = dir.join("owner.rel");
    fs::write(&path, r#"[{"id":"legacy","current_node":"reply","mapping":{
        "summary":{"parent":null,"children":["reply"],"message":{
            "id":"summary-message","author":{"role":"assistant"},"channel":"analysis","create_time":1,
            "content":{"content_type":"reasoning_recap","content":"synthetic recap"}}},
        "reply":{"parent":"summary","children":[],"message":{
            "id":"reply-message","author":{"role":"assistant"},"create_time":2,
            "content":{"content_type":"text","parts":["synthetic reply"]}}}
    }}]"#).unwrap();
    let plan = || NativeImportPlan::from_path(&path, NativeImportFormat::ChatGpt, None).unwrap();
    let id;
    {
        let mut legacy = plan();
        if let NativeSource::File { echo, .. } = &mut legacy.source {
            echo.clear();
        }
        let mut writer = RelWriter::create_current_path(&rel, [0x36; 16]).unwrap();
        let staged = legacy.stage(&mut writer, "authenticated", || true).unwrap();
        id = staged.import_id;
        assert_eq!(staged.echo_imported, 0);
        assert!(
            writer
                .read_session()
                .echo_for_turn("legacy", "reply")
                .unwrap()
                .is_empty()
        );
    }
    {
        let mut writer = RelWriter::open_path_current(&rel).unwrap();
        let staged = plan().stage(&mut writer, "authenticated", || true).unwrap();
        assert_eq!(staged.import_id, id);
        assert!(staged.already_staged);
        assert_eq!(staged.turns_already_present, 1);
        assert_eq!(staged.turns_imported, 0);
        assert_eq!(staged.echo_imported, 1);
        assert_eq!(writer.read_session().rel_turn_count(), 1);
    }
    {
        let before = fs::read(&rel).unwrap();
        let mut writer = RelWriter::open_path_current(&rel).unwrap();
        let staged = plan().stage(&mut writer, "authenticated", || true).unwrap();
        assert_eq!(staged.echo_already_present, 1);
        assert_eq!(staged.echo_imported, 0);
        drop(writer);
        assert_eq!(fs::read(&rel).unwrap(), before);
    }
    fs::remove_dir_all(dir).unwrap();
}
