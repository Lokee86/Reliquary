use super::*;
use crate::{
    DreamOwnerWriter, commit_prepared_native_import_with_routed_receipts,
    commit_prepared_native_ingest,
    dream_fixed_pool::{
        FixedDreamRun, settle_fixed_dream,
        tests::{Script, evaluate_step, profile, publish_step},
    },
    prepare_native_ingest_from_claim,
};
use reliquary_insomnia::{InsomniaCandidate, InsomniaExtraction, InsomniaOwnership};
use reliquary_owner_session::{
    CompletionCheck, FixedDreamScope, GraphAdmission, MemoryVectorRow, RelSession,
    model::{
        CompatibilityProfileId, ImportedBranch, ImportedConversation, ImportedMessage,
        InsomniaEpisodeId, MemoryId, MoveRequest,
    },
};
use reliquary_switchboard::GeneralEndpoint;
use std::{
    fs,
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(1);

#[test]
fn prepared_real_import_publication_keeps_epoch_fence_and_reopens() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "prepared-import-{}-{}.rel",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let owner = [0x6f; 16];
    let rollout = "The release uses a staged rollout.";
    let rollback = "A rollback can be triggered from the dashboard.";
    let text = format!("{rollout} {rollback}");
    let mut writer = RelWriter::create_current_path(&path, owner).unwrap();
    let source = ImportReceipt {
        copied_source_phy: None,
        schema_version: 1,
        owner_uuid: owner,
        import_key: [0x72; 32],
        source_namespace: "test/source".into(),
        source_format: "normalized-v1".into(),
        source_digest: [0x72; 32],
        receipt_digest: [0; 32],
        conversations: vec![ImportedConversation {
            source_id: "c".into(),
            conversation_id: "c".into(),
            title: None,
            messages: vec![ImportedMessage {
                source_author: None,
                source_id: "n".into(),
                revision: "1".into(),
                source_parent_id: None,
                replaces: None,
                deleted: false,
                node_id: Some("n".into()),
                fingerprint: [0x73; 32],
                artifacts: vec![],
            }],
            branches: vec![ImportedBranch {
                source_id: "main".into(),
                branch_id: "main".into(),
                leaf_node_id: Some("n".into()),
                canonical: true,
            }],
        }],
    };
    let mut batch = NativeImportBatch {
        source,
        started_at_ns: 10,
        turns: vec![(
            TurnInput {
                id: "n".into(),
                conversation_id: "c".into(),
                parent_id: None,
                role: "user".into(),
                principal_id: Some("alice".into()),
                timestamp_ns: 1,
                content: text,
                attachments: vec![],
                project_attachments: vec![],
            },
            Branch {
                id: "main".into(),
                conversation_id: "c".into(),
                leaf_node_id: "n".into(),
                canonical: true,
            },
        )],
        episodes: vec![NativeImportEpisode {
            conversation_id: "c".into(),
            start_node_id: "n".into(),
            end_node_id: "n".into(),
            finalized_at_ns: 11,
        }],
    };
    for position in 2..=25 {
        let (mut turn, mut branch) = batch.turns.last().unwrap().clone();
        let parent = turn.id;
        turn.id = format!("n-{position}");
        turn.parent_id = Some(parent.clone());
        turn.timestamp_ns = position;
        branch.leaf_node_id = turn.id.clone();
        batch.source.conversations[0]
            .messages
            .push(ImportedMessage {
                source_author: None,
                source_id: turn.id.clone(),
                revision: "1".into(),
                source_parent_id: Some(parent),
                replaces: None,
                deleted: false,
                node_id: Some(turn.id.clone()),
                fingerprint: [position as u8; 32],
                artifacts: vec![],
            });
        batch.turns.push((turn, branch));
    }
    batch.source.conversations[0].branches[0].leaf_node_id = Some("n-25".into());
    batch.episodes[0].end_node_id = "n-2".into();
    batch.episodes[0].finalized_at_ns = 26;
    batch.episodes.push(NativeImportEpisode {
        conversation_id: "c".into(),
        start_node_id: "n-3".into(),
        end_node_id: "n-25".into(),
        finalized_at_ns: 26,
    });
    let staged = stage_native_import(&mut writer, batch).unwrap();
    let episode = staged.episodes[0];
    let tail_claim = writer
        .claim_native_import_episode(&staged.import_id, staged.episodes[1], "worker", 30, 1000)
        .unwrap();
    let tail = prepare_native_ingest_from_claim(
        &tail_claim,
        InsomniaExtraction {
            candidates: vec![],
            rejected: vec![],
        },
    )
    .unwrap();
    commit_prepared_native_import_with_routed_receipts(
        &mut writer,
        &staged.import_id,
        &tail,
        &tail_claim.work,
        "test",
        "v1",
        31,
        &[],
    )
    .unwrap();
    let claim = writer
        .claim_native_import_episode(&staged.import_id, episode, "worker", 30, 1000)
        .unwrap();
    let prepared = two_memories(&claim, rollout, rollback);
    assert_eq!(prepared.project_memories().count(), 2);
    drop(writer);
    let before = fs::read(&path).unwrap();
    writer = RelWriter::open_path_current(&path).unwrap();
    assert!(
        commit_prepared_native_ingest(&mut writer, &prepared, &claim.work, "test", "v1", 21)
            .is_err()
    );
    assert!(
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            "wrong-import",
            &prepared,
            &claim.work,
            "test",
            "v1",
            31,
            &[]
        )
        .is_err()
    );
    drop(writer);
    assert_eq!(fs::read(&path).unwrap(), before);
    writer = RelWriter::open_path_current(&path).unwrap();
    assert_eq!(
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            &staged.import_id,
            &prepared,
            &claim.work,
            "test",
            "v1",
            31,
            &[]
        )
        .unwrap(),
        CompletionCheck::Apply
    );
    drop(writer);
    let accepted = fs::read(&path).unwrap();
    writer = RelWriter::open_path_current(&path).unwrap();
    assert!(
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            "wrong-import",
            &prepared,
            &claim.work,
            "test",
            "v1",
            31,
            &[]
        )
        .is_err()
    );
    drop(writer);
    assert_eq!(fs::read(&path).unwrap(), accepted);
    writer = RelWriter::open_path_current(&path).unwrap();
    assert_eq!(
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            &staged.import_id,
            &prepared,
            &claim.work,
            "test",
            "v1",
            31,
            &[]
        )
        .unwrap(),
        CompletionCheck::AlreadyAccepted
    );
    drop(writer);
    assert_eq!(fs::read(&path).unwrap(), accepted);
    writer = RelWriter::open_path_current(&path).unwrap();
    let ids = writer.native_import_memory_ids(&staged.import_id).unwrap();
    assert_eq!(ids.len(), 2);
    let turn = writer.read_session().rel_turn_count();
    assert_eq!(turn, 25);
    let (profile, rows, script) = start_dream(&mut writer, &staged.import_id, &ids);
    let run = FixedDreamRun {
        scope: FixedDreamScope::Import(staged.import_id.clone()),
        profile,
        model: script.model(),
        route_policy: [0; 32],
    };
    drop(writer);
    writer = RelWriter::open_path_current(&path).unwrap();
    evaluate_step(&mut DreamOwnerWriter::Rel(&mut writer), &run, &ids, &script);
    assert_eq!(script.calls(), [1, 1]);
    for row in &rows {
        let cut = reliquary_owner_session::DreamMemoryCut {
            id: row.memory_id,
            revision: row.revision,
            body_id: row.body_id,
        };
        let pass = RelWriter::native_import_dream_identity(&staged.import_id, row.memory_id).0;
        let admission = writer
            .begin_native_import_dream_frontier(&staged.import_id, pass.clone(), cut, vec![], turn)
            .unwrap();
        // The second sibling has a higher version in the same birth frame.
        // Its historical population must still exclude both siblings.
        assert!(admission.preexisting_ids.is_empty());
    }
    let capture = publish_step(&mut DreamOwnerWriter::Rel(&mut writer), &run, &ids);
    drop(writer);
    writer = RelWriter::open_path_current(&path).unwrap();
    assert_eq!(
        publish_step(&mut DreamOwnerWriter::Rel(&mut writer), &run, &ids),
        capture
    );
    settle_fixed_dream(&mut DreamOwnerWriter::Rel(&mut writer), capture, 31).unwrap();
    assert_eq!(script.calls(), [1, 1]);
    let input = writer
        .native_import_freshness_input(&staged.import_id)
        .unwrap();
    assert_eq!(
        input
            .historical_events
            .iter()
            .map(|event| event.position)
            .collect::<Vec<_>>(),
        vec![2, 2]
    );
    settle_native_import(&mut writer, &staged.import_id).unwrap();
    writer
        .complete_native_import(&staged.import_id, 32)
        .unwrap();
    drop(writer);
    let grant = GraphAdmission::for_replay(owner, [], [], [], [], []);
    let reopened = RelSession::open_path(&path, &grant, [], []).unwrap();
    let receipt = reopened
        .insomnia_receipt(InsomniaEpisodeId(episode.0), claim.work.attempt_count)
        .unwrap();
    assert_eq!(receipt.memory_ids.len(), 2);
    assert!(matches!(
        reopened.import_status(&staged.import_id),
        Some(reliquary_owner_session::records::ImportEpochStatus::Completed { .. })
    ));
    assert!(reopened.has_archive_timeline_freshness(&staged.import_id));
    for id in ids {
        let record = reopened
            .freshness_record_through_turn(reliquary_owner_session::FreshnessMemoryId(id.0), turn)
            .unwrap()
            .unwrap();
        assert_eq!(record.admitted_at_turn, Some(2));
        assert_eq!(record.accounted_turn, Some(22));
        assert_eq!(record.score, 98);
    }
    drop(reopened);
    fs::remove_file(path).unwrap();
}

fn two_memories(
    claim: &reliquary_owner_session::RelInsomniaClaimInput,
    rollout: &str,
    rollback: &str,
) -> crate::PreparedIngest {
    prepare_native_ingest_from_claim(
        claim,
        InsomniaExtraction {
            candidates: [("Release rollout", rollout), ("Release rollback", rollback)]
                .into_iter()
                .map(|(title, content)| InsomniaCandidate {
                    authority_kind: "direct".into(),
                    category: "fact".into(),
                    memory_type: "project".into(),
                    temporal_status: "current".into(),
                    ownership: InsomniaOwnership::Project,
                    title: title.into(),
                    content: content.into(),
                    source_node_id: "n".into(),
                    source_quote: content.into(),
                    authority_source: None,
                    grounding_source: None,
                    routing_mentions: vec![],
                })
                .collect(),
            rejected: vec![],
        },
    )
    .unwrap()
}

fn memory_vectors(rel: &RelSession, ids: &[MemoryId]) -> Vec<MemoryVectorRow> {
    ids.iter()
        .map(|&id| {
            let record = rel.current_memory(id).unwrap().record;
            MemoryVectorRow {
                memory_id: record.id,
                revision: record.revision,
                body_id: record.body_id,
                vector: vec![1.0, 0.0],
            }
        })
        .collect()
}

fn start_dream(
    writer: &mut RelWriter,
    import: &str,
    ids: &[MemoryId],
) -> (CompatibilityProfileId, Vec<MemoryVectorRow>, Script) {
    let profile = writer
        .publish_native_import_profile(import, profile())
        .unwrap();
    let rows = memory_vectors(writer.read_session(), ids);
    writer
        .publish_native_import_memory_vectors(import, profile, &rows)
        .unwrap();
    let script = Script::default();
    let run = FixedDreamRun {
        scope: FixedDreamScope::Import(import.into()),
        profile,
        model: script.model(),
        route_policy: [0; 32],
    };
    evaluate_step(&mut DreamOwnerWriter::Rel(writer), &run, ids, &script);
    assert_eq!(script.calls(), [1, 0]);
    (profile, rows, script)
}

#[test]
fn moving_during_fixed_dream_retires_only_the_departed_pool() {
    use crate::native_import_source::{
        HermesCopiedAuthor, HermesCopiedMessage, HermesCopiedRole, HermesCopiedSnapshot,
        HermesCopyScope, NativeImportPlan,
    };
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "moving-dream-{}-{}.rel",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let target = path.with_extension("destination.rel");
    let mut writer = RelWriter::create_current_path(&path, [66; 16]).unwrap();
    let mut destination = RelWriter::create_current_path(&target, [67; 16]).unwrap();
    let scope = HermesCopyScope::new("project".into(), "release".into()).unwrap();
    let rollout = "The release uses a staged rollout.";
    let rollback = "A rollback can be triggered from the dashboard.";
    let staged = NativeImportPlan::from_hermes_copy(HermesCopiedSnapshot {
        scope: scope.clone(),
        branch_id: None,
        source_revision: None,
        messages: vec![HermesCopiedMessage {
            message_uid: "n".into(),
            role: HermesCopiedRole::User,
            timestamp_ns: 1,
            content: format!("{rollout} {rollback}"),
            author: Some(HermesCopiedAuthor {
                id: Some("alice".into()),
                is_bot: Some(false),
            }),
        }],
    })
    .unwrap()
    .stage(&mut writer, "alice", || true)
    .unwrap();
    let mut episode = None;
    writer
        .read_session()
        .scoped_insomnia_status(Some(&staged.import_id), 30, |r| episode = Some(r.id))
        .unwrap();
    let claim = writer
        .claim_native_import_episode(&staged.import_id, episode.unwrap(), "worker", 30, 1000)
        .unwrap();
    let prepared = two_memories(&claim, rollout, rollback);
    commit_prepared_native_import_with_routed_receipts(
        &mut writer,
        &staged.import_id,
        &prepared,
        &claim.work,
        "test",
        "v1",
        31,
        &[],
    )
    .unwrap();
    let ids = writer.native_import_memory_ids(&staged.import_id).unwrap();
    start_dream(&mut writer, &staged.import_id, &ids);
    let pool = writer
        .read_session()
        .management_read()
        .fixed_dream_capture()
        .unwrap()
        .id;
    let request = MoveRequest {
        id: "mid-dream".into(),
        head: staged.source_sha256,
        conversation: scope.conversation_id(),
        source_id: scope.session_id().into(),
        namespace: scope.namespace("alice"),
        source: writer.owner_id(),
        destination: destination.owner_id(),
    };
    let t = writer
        .prepare_conversation_move(&destination, request)
        .unwrap();
    writer.move_conversation(&mut destination, &t).unwrap();
    assert!(writer.finish_fixed_dream(pool).is_err());
    drop((writer, destination));
    let old = RelSession::open_path_current(&path).unwrap();
    let next = RelSession::open_path_current(&target).unwrap();
    assert!(old.management_read().fixed_dream_capture().is_none());
    assert!(next.management_read().fixed_dream_capture().is_none());
    let targets = next.moved_processing_targets().collect::<Vec<_>>();
    assert_eq!(targets.len(), 2);
    assert_eq!(next.perception_source_cut().settlements, 0);
    let rows = memory_vectors(&next, &targets);
    drop((old, next));

    // Local processing must settle the two transferred Memories exactly once.
    let mut destination = RelWriter::open_path_current(&target).unwrap();
    let profile = destination
        .publish_compatibility_profile(profile())
        .unwrap();
    destination.publish_memory_vectors(profile, &rows).unwrap();
    let script = Script::default();
    let run = FixedDreamRun {
        scope: FixedDreamRun::live_scope(destination.owner_id(), None, script.model(), [0; 32]),
        profile,
        model: script.model(),
        route_policy: [0; 32],
    };
    let mut owner = DreamOwnerWriter::Rel(&mut destination);
    evaluate_step(&mut owner, &run, &targets, &script);
    evaluate_step(&mut owner, &run, &targets, &script);
    let capture = publish_step(&mut owner, &run, &targets);
    settle_fixed_dream(&mut owner, capture, 40).unwrap();
    drop(destination);
    let reopened = RelSession::open_path_current(&target).unwrap();
    assert_eq!(reopened.perception_source_cut().settlements, 2);
    drop(reopened);
    fs::remove_file(path).unwrap();
    fs::remove_file(target).unwrap();
}

#[test]
fn close_archive_stage_preserves_a_b_receipts_and_resumes_fifo_with_chronological_freshness() {
    use crate::native_import_source::{
        NativeImportFormat, NativeImportPlan, NativeImportState, native_import_status,
    };
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "archive-close-{}-{}.rel",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let a_path = path.with_extension("a.json");
    let b_path = path.with_extension("b.json");
    let rollout = "The release uses a staged rollout.";
    let rollback = "A rollback can be triggered from the dashboard.";
    for (p, conversation, text, timestamp) in [
        (&a_path, "a", format!("{rollout} {rollback}"), 1),
        (&b_path, "b", "A later imported source.".to_owned(), 2),
    ] {
        let data = serde_json::json!([{
            "id":conversation, "current_node":"n",
            "mapping":{"n":{"parent":null,"children":[],"message":{
                "id":"n","author":{"role":"user"},"create_time":timestamp,
                "content":{"content_type":"text","parts":[text]}
            }}}
        }]);
        fs::write(p, serde_json::to_vec(&data).unwrap()).unwrap();
    }
    let owner = [0x68; 16];
    let plan = |p: &std::path::Path| {
        NativeImportPlan::from_path(p, NativeImportFormat::ChatGpt, None).unwrap()
    };
    let (a, b);
    {
        let mut writer = RelWriter::create_current_path(&path, owner).unwrap();
        a = plan(&a_path).stage(&mut writer, "alice", || true).unwrap();
        assert!(
            writer
                .close_native_import_archive_stage(&a.import_id)
                .unwrap()
        );
        assert!(
            !writer
                .close_native_import_archive_stage(&a.import_id)
                .unwrap()
        );
        assert_eq!(
            native_import_status(writer.read_session(), &a.import_id)
                .unwrap()
                .state,
            NativeImportState::ArchiveClosed
        );
        assert_eq!(writer.read_session().rel_turn_count(), 1);
        let error = writer.validate_live_processing().unwrap_err();
        assert!(
            error
                .to_string()
                .contains("fenced by an archive-closed import epoch")
        );
    }
    {
        let mut writer = RelWriter::open_path_current(&path).unwrap();
        assert_eq!(
            writer
                .read_session()
                .native_import_archive_close_cut(&a.import_id),
            Some(1)
        );
        // Windows owner fences permit byte comparisons only after the
        // exclusive writer closes. Validate actual copied source admission.
        drop(writer);
        let before = fs::read(&path).unwrap();
        writer = RelWriter::open_path_current(&path).unwrap();
        let error = writer
            .start_native_import(
                &"12".repeat(32),
                "synthetic-copy",
                "hermes-source-copied-snapshot-v1",
                1,
            )
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("resume the archive-closed batches")
        );
        drop(writer);
        assert_eq!(fs::read(&path).unwrap(), before);
        writer = RelWriter::open_path_current(&path).unwrap();
        b = plan(&b_path).stage(&mut writer, "alice", || true).unwrap();
        assert_eq!(
            plan(&a_path)
                .stage(&mut writer, "alice", || true)
                .unwrap()
                .receipt_digest,
            a.receipt_digest
        );
        assert_eq!(writer.read_session().rel_turn_count(), 2);
        let mut counts = Vec::new();
        writer
            .read_session()
            .scoped_insomnia_status(Some(&a.import_id), 1, |s| counts.push(s))
            .unwrap();
        assert_eq!(counts.len(), 1);
        assert!(counts[0].due);
        assert!(
            writer
                .bind_native_import_processing(&b.import_id, [1; 32], None)
                .is_err()
        );
        assert!(
            writer
                .claim_native_import_episode(
                    &b.import_id,
                    reliquary_owner_session::model::EpisodeId(b.episode_ids[0]),
                    "worker",
                    30,
                    1000,
                )
                .is_err()
        );
        assert!(
            writer
                .bind_native_import_processing(&a.import_id, [1; 32], None)
                .is_err()
        );
        assert!(
            writer
                .close_native_import_archive_stage(&b.import_id)
                .unwrap()
        );
        assert!(
            writer
                .bind_native_import_processing(&b.import_id, [1; 32], None)
                .is_err()
        );
    }
    let a_ids;
    {
        let mut writer = RelWriter::open_path_current(&path).unwrap();
        writer
            .bind_native_import_processing(&a.import_id, [1; 32], None)
            .unwrap();
        assert!(
            writer
                .close_native_import_archive_stage(&a.import_id)
                .is_err()
        );
        let claim = writer
            .claim_native_import_episode(
                &a.import_id,
                reliquary_owner_session::model::EpisodeId(a.episode_ids[0]),
                "worker",
                30,
                1000,
            )
            .unwrap();
        let prepared = two_memories(&claim, rollout, rollback);
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            &a.import_id,
            &prepared,
            &claim.work,
            "test",
            "v1",
            31,
            &[],
        )
        .unwrap();
        a_ids = writer.native_import_memory_ids(&a.import_id).unwrap();
        let (profile, _, script) = start_dream(&mut writer, &a.import_id, &a_ids);
        let run = FixedDreamRun {
            scope: FixedDreamScope::Import(a.import_id.clone()),
            profile,
            model: script.model(),
            route_policy: [0; 32],
        };
        evaluate_step(
            &mut DreamOwnerWriter::Rel(&mut writer),
            &run,
            &a_ids,
            &script,
        );
        let capture = publish_step(&mut DreamOwnerWriter::Rel(&mut writer), &run, &a_ids);
        settle_fixed_dream(&mut DreamOwnerWriter::Rel(&mut writer), capture, 32).unwrap();
        let input = writer.native_import_freshness_input(&a.import_id).unwrap();
        assert_eq!(input.settlement_cut, 1);
        assert_eq!(writer.read_session().rel_turn_count(), 2);
        settle_native_import(&mut writer, &a.import_id).unwrap();
        let completed_at = native_import_status(writer.read_session(), &a.import_id)
            .unwrap()
            .started_at_ns
            + 1;
        writer
            .complete_native_import(&a.import_id, completed_at)
            .unwrap();
    }
    {
        let mut writer = RelWriter::open_path_current(&path).unwrap();
        assert_eq!(
            native_import_status(writer.read_session(), &b.import_id)
                .unwrap()
                .state,
            NativeImportState::ArchiveClosed
        );
        writer
            .bind_native_import_processing(&b.import_id, [1; 32], None)
            .unwrap();
        // A's admitted Memories are pre-existing at B's resumed semantic cut.
        assert!(
            a_ids
                .iter()
                .all(|id| writer.native_import_dream_candidate_ready(&b.import_id, *id))
        );
        let claim = writer
            .claim_native_import_episode(
                &b.import_id,
                reliquary_owner_session::model::EpisodeId(b.episode_ids[0]),
                "worker",
                40,
                1000,
            )
            .unwrap();
        let prepared = prepare_native_ingest_from_claim(
            &claim,
            InsomniaExtraction {
                candidates: vec![],
                rejected: vec![],
            },
        )
        .unwrap();
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            &b.import_id,
            &prepared,
            &claim.work,
            "test",
            "v1",
            41,
            &[],
        )
        .unwrap();
        writer
            .publish_native_import_profile(&b.import_id, profile())
            .unwrap();
        let input = writer.native_import_freshness_input(&b.import_id).unwrap();
        assert_eq!(input.base_cut, 1);
        assert_eq!(input.settlement_cut, 2);
        assert_eq!(input.initial_records.len(), 2);
        assert!(
            input
                .initial_records
                .values()
                .all(|r| r.admitted_at_turn == Some(1))
        );
        settle_native_import(&mut writer, &b.import_id).unwrap();
        let completed_at = native_import_status(writer.read_session(), &b.import_id)
            .unwrap()
            .started_at_ns
            + 1;
        writer
            .complete_native_import(&b.import_id, completed_at)
            .unwrap();
    }
    {
        let writer = RelWriter::open_path_current(&path).unwrap();
        let session = writer.read_session();
        assert_eq!(session.rel_turn_count(), 2);
        assert_eq!(
            native_import_status(session, &a.import_id).unwrap().state,
            NativeImportState::Completed
        );
        assert_eq!(
            native_import_status(session, &b.import_id).unwrap().state,
            NativeImportState::Completed
        );
        for id in a_ids {
            let record = session
                .freshness_record_through_turn(reliquary_owner_session::FreshnessMemoryId(id.0), 2)
                .unwrap()
                .unwrap();
            assert_eq!(record.admitted_at_turn, Some(1));
        }
        assert!(writer.validate_live_processing().is_ok());
    }
    fs::remove_file(path).unwrap();
    fs::remove_file(a_path).unwrap();
    fs::remove_file(b_path).unwrap();
}

#[test]
fn large_single_turn_import_publishes_using_admitted_episode_not_supplemental_limit() {
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "large-publication-{}-{}.rel",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let owner = [0x6b; 16];
    let rollout = "The release uses a staged rollout.";
    let rollback = "A rollback can be triggered from the dashboard.";
    let text = format!("{rollout} {rollback} {}", "x".repeat(190 * 1024));
    let mut writer = RelWriter::create_current_path(&path, owner).unwrap();
    let turns = [
        ("n", None, text),
        ("later", Some("n"), "A second turn.".into()),
    ];
    let source = ImportReceipt {
        copied_source_phy: None,
        schema_version: 1,
        owner_uuid: owner,
        import_key: [0x7b; 32],
        source_namespace: "test/large-evidence".into(),
        source_format: "normalized-v1".into(),
        source_digest: [0x7b; 32],
        receipt_digest: [0; 32],
        conversations: vec![ImportedConversation {
            source_id: "c".into(),
            conversation_id: "c".into(),
            title: None,
            messages: turns
                .iter()
                .enumerate()
                .map(|(index, (node, parent, _))| ImportedMessage {
                    source_author: None,
                    source_id: (*node).into(),
                    revision: "1".into(),
                    source_parent_id: parent.map(str::to_owned),
                    replaces: None,
                    deleted: false,
                    node_id: Some((*node).into()),
                    fingerprint: [index as u8 + 1; 32],
                    artifacts: vec![],
                })
                .collect(),
            branches: vec![ImportedBranch {
                source_id: "main".into(),
                branch_id: "main".into(),
                leaf_node_id: Some("later".into()),
                canonical: true,
            }],
        }],
    };
    let batch = NativeImportBatch {
        source,
        started_at_ns: 10,
        episodes: turns
            .iter()
            .map(|(node, _, _)| NativeImportEpisode {
                conversation_id: "c".into(),
                start_node_id: (*node).into(),
                end_node_id: (*node).into(),
                finalized_at_ns: 11,
            })
            .collect(),
        turns: turns
            .into_iter()
            .enumerate()
            .map(|(index, (node, parent, content))| {
                (
                    TurnInput {
                        id: node.into(),
                        conversation_id: "c".into(),
                        parent_id: parent.map(str::to_owned),
                        role: "user".into(),
                        principal_id: Some("alice".into()),
                        timestamp_ns: index as i64 + 1,
                        content,
                        attachments: vec![],
                        project_attachments: vec![],
                    },
                    Branch {
                        id: "main".into(),
                        conversation_id: "c".into(),
                        leaf_node_id: node.into(),
                        canonical: true,
                    },
                )
            })
            .collect(),
    };
    let staged = stage_native_import(&mut writer, batch).unwrap();
    let claim = writer
        .claim_native_import_episode(&staged.import_id, staged.episodes[0], "worker", 30, 1000)
        .unwrap();
    assert!(claim.turns[0].content.len() > crate::MAX_INGEST_EVIDENCE_BYTES);
    let prepared = two_memories(&claim, rollout, rollback);
    let later = writer
        .claim_native_import_episode(&staged.import_id, staged.episodes[1], "worker", 30, 1000)
        .unwrap();
    let supplemental = crate::resolve_import_insomnia_evidence(
        writer.read_session(),
        &staged.import_id,
        &later,
        &[reliquary_insomnia::EvidenceRequest {
            kind: "turn".into(),
            conversation_id: "c".into(),
            node_id: "n".into(),
            start_node_id: String::new(),
            end_node_id: String::new(),
            query: String::new(),
            limit: 1,
        }],
    )
    .unwrap();
    assert!(supplemental.turns.is_empty());
    assert!(supplemental.results[0].error.is_some());

    assert_eq!(
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            &staged.import_id,
            &prepared,
            &claim.work,
            "test",
            "v1",
            31,
            &[],
        )
        .unwrap(),
        CompletionCheck::Apply
    );
    drop(writer);
    let accepted = fs::read(&path).unwrap();
    let mut writer = RelWriter::open_path_current(&path).unwrap();

    let receipt = writer
        .read_session()
        .insomnia_receipt(
            InsomniaEpisodeId(claim.episode.id.0),
            claim.work.attempt_count,
        )
        .unwrap();
    assert_eq!(receipt.memory_ids.len(), 2);
    assert_ne!(receipt.memory_ids[0], receipt.memory_ids[1]);
    assert_eq!(
        commit_prepared_native_import_with_routed_receipts(
            &mut writer,
            &staged.import_id,
            &prepared,
            &claim.work,
            "test",
            "v1",
            31,
            &[],
        )
        .unwrap(),
        CompletionCheck::AlreadyAccepted
    );
    drop(writer);
    assert_eq!(fs::read(&path).unwrap(), accepted);
    fs::remove_file(path).unwrap();
}

#[test]
fn foreground_round_pins_accepted_siblings_and_preserves_retry_and_hold() {
    use crate::native_import_source::{NativeImportFormat, NativeImportPlan};
    use reliquary_owner_session::{InsomniaWorkState, model::EpisodeId};
    let root = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join(".test-tmp");
    fs::create_dir_all(&root).unwrap();
    let path = root.join(format!(
        "foreground-round-{}-{}.rel",
        std::process::id(),
        NEXT.fetch_add(1, Ordering::Relaxed)
    ));
    let input = path.with_extension("json");
    let rollout = "The release uses a staged rollout.";
    let rollback = "A rollback can be triggered from the dashboard.";
    let followup = "The follow-up uses a checklist.";
    let color = "The checklist is blue.";
    let data= [("a",format!("{rollout} {rollback}"),1),("b",format!("{followup} {color}"),2),("c","Held work.".into(),3)].into_iter().map(|(id,text,time)|serde_json::json!({"id":id,"current_node":"n","mapping":{"n":{"parent":null,"children":[],"message":{"id":"n","author":{"role":"user"},"create_time":time,"content":{"content_type":"text","parts":[text]}}}}})).collect::<Vec<_>>();
    fs::write(&input, serde_json::to_vec(&data).unwrap()).unwrap();
    let mut writer = RelWriter::create_current_path(&path, [0x75; 16]).unwrap();
    let staged = NativeImportPlan::from_path(&input, NativeImportFormat::ChatGpt, None)
        .unwrap()
        .stage(&mut writer, "alice", || true)
        .unwrap();
    let id = &staged.import_id;
    writer
        .bind_native_import_processing(id, [1; 32], None)
        .unwrap();
    writer.begin_native_import_foreground(id, 30).unwrap();
    let pending = writer
        .read_session()
        .native_import_foreground_remaining(id, 30)
        .unwrap();
    assert_eq!(pending.len(), 3);
    let claim = writer
        .claim_native_import_episode(id, pending[0], "worker", 30, 1000)
        .unwrap();
    let accepted = two_memories(&claim, rollout, rollback);
    commit_prepared_native_import_with_routed_receipts(
        &mut writer,
        id,
        &accepted,
        &claim.work,
        "test",
        "v1",
        31,
        &[],
    )
    .unwrap();
    assert!(!writer.admit_native_import_foreground(id, 31).unwrap());
    assert!(writer.native_import_memory_ids(id).is_err());
    let retry = writer
        .claim_native_import_episode(id, pending[1], "worker", 32, 1000)
        .unwrap();
    writer
        .defer_insomnia_claim(
            Some(id),
            &retry,
            33,
            1000,
            "insomnia_diagnostic:insomnia_extraction_schema:0".into(),
            None,
        )
        .unwrap();
    let held = writer
        .claim_native_import_episode(id, pending[2], "worker", 34, 1000)
        .unwrap();
    writer
        .hold_native_import_claim(
            id,
            &held,
            35,
            "insomnia_diagnostic:insomnia_evidence_validation:0".into(),
            None,
        )
        .unwrap();
    // Crash after durable retry/hold publication and before foreground receipt.
    drop(writer);
    let mut writer = RelWriter::open_path_current(&path).unwrap();
    assert!(writer.admit_native_import_foreground(id, 35).unwrap());
    assert!(
        writer
            .claim_native_import_episode(id, pending[1], "worker", 1001, 1000)
            .is_err()
    );
    let ids = writer.native_import_memory_ids(id).unwrap();
    assert_eq!(ids.len(), 2);
    let (profile, _, script) = start_dream(&mut writer, id, &ids);
    let run = FixedDreamRun {
        scope: FixedDreamScope::Import(id.clone()),
        profile,
        model: script.model(),
        route_policy: [0; 32],
    };
    evaluate_step(&mut DreamOwnerWriter::Rel(&mut writer), &run, &ids, &script);
    let capture = publish_step(&mut DreamOwnerWriter::Rel(&mut writer), &run, &ids);
    settle_fixed_dream(&mut DreamOwnerWriter::Rel(&mut writer), capture, 36).unwrap();
    let plan = NativeImportPostprocessingPlan {
        memory_vector_profiles: vec![profile],
        ..Default::default()
    };
    validate_native_import_postprocessing_plan(&writer, id, &plan).unwrap();
    let receipt = writer
        .publish_native_import_foreground_ready(id, [0, 2, 2, 0])
        .unwrap();
    assert_eq!(receipt.insomnia_completed, 1);
    assert_eq!(receipt.exceptions.len(), 2);
    assert!(
        receipt
            .exceptions
            .iter()
            .any(|e| e.episode_id == pending[1].0
                && e.state == InsomniaWorkState::Failed
                && e.retry_after_ns == Some(1000))
    );
    assert!(
        receipt
            .exceptions
            .iter()
            .any(|e| e.episode_id == pending[2].0 && e.state == InsomniaWorkState::Held)
    );
    assert!(writer.read_session().native_import_settlement(id).is_none());
    drop(writer);
    let mut writer = RelWriter::open_path_current(&path).unwrap();
    assert_eq!(
        writer.read_session().native_import_foreground_receipt(id),
        Some(&receipt)
    );
    assert!(writer.read_session().native_import_foreground_ready(id));
    assert!(
        writer
            .claim_native_import_episode(id, EpisodeId(pending[1].0), "worker", 1001, 1000)
            .is_err()
    );
    writer.finish_native_import_foreground(id).unwrap();
    assert!(writer.read_session().native_import_background_suspended(id));
    assert!(writer.validate_live_processing().is_ok());
    let second_path = path.with_extension("second.json");
    fs::write(&second_path,serde_json::to_vec(&serde_json::json!([{"id":"later","current_node":"n","mapping":{"n":{"parent":null,"children":[],"message":{"id":"n","author":{"role":"user"},"create_time":4,"content":{"content_type":"text","parts":["Independent new source"]}}}}}])).unwrap()).unwrap();
    let second = NativeImportPlan::from_path(&second_path, NativeImportFormat::ChatGpt, None)
        .unwrap()
        .stage(&mut writer, "alice", || true)
        .unwrap();
    writer
        .bind_native_import_processing(&second.import_id, [1; 32], None)
        .unwrap();
    let claim = writer
        .claim_native_import_episode(
            &second.import_id,
            EpisodeId(second.episode_ids[0]),
            "worker",
            50,
            1000,
        )
        .unwrap();
    let empty = prepare_native_ingest_from_claim(
        &claim,
        InsomniaExtraction {
            candidates: vec![],
            rejected: vec![],
        },
    )
    .unwrap();
    commit_prepared_native_import_with_routed_receipts(
        &mut writer,
        &second.import_id,
        &empty,
        &claim.work,
        "test",
        "v1",
        51,
        &[],
    )
    .unwrap();
    writer
        .publish_native_import_profile(&second.import_id, crate::dream_fixed_pool::tests::profile())
        .unwrap();
    settle_native_import(&mut writer, &second.import_id).unwrap();
    let completed_at =
        crate::native_import_source::native_import_status(writer.read_session(), &second.import_id)
            .unwrap()
            .started_at_ns
            + 1;
    let (second_receipt, _) = writer
        .complete_native_import(&second.import_id, completed_at)
        .unwrap();
    drop(writer);
    let mut writer = RelWriter::open_path_current(&path).unwrap();
    assert!(writer.read_session().native_import_background_suspended(id));
    writer
        .bind_native_import_processing(id, [1; 32], None)
        .unwrap();
    let retry = writer
        .claim_native_import_episode(id, pending[1], "worker", 1001, 1000)
        .unwrap();
    let new = two_memories(&retry, followup, color);
    commit_prepared_native_import_with_routed_receipts(
        &mut writer,
        id,
        &new,
        &retry.work,
        "test",
        "v1",
        1002,
        &[],
    )
    .unwrap();
    assert_eq!(writer.native_import_memory_ids(id).unwrap().len(), 4);
    assert_eq!(
        writer.read_session().native_import_foreground_receipt(id),
        Some(&receipt)
    );
    assert!(writer.read_session().native_import_settlement(id).is_none());
    assert_eq!(writer.read_session().rel_turn_count(), 4);
    let reliquary_owner_session::records::ImportEpochStatus::Completed { complete, .. } = writer
        .read_session()
        .import_status(&second.import_id)
        .unwrap()
    else {
        panic!("unrelated import must remain completed")
    };
    assert_eq!(complete, second_receipt);
    for memory in ids {
        assert!(
            writer.initial_dream_settled(&RelWriter::native_import_dream_identity(id, memory).0)
        );
    }
    // Reopen after the late accepted grouped Memory publication, before the
    // downstream cohort's proof or queue completion. No repeated extraction.
    drop(writer);
    let mut writer = RelWriter::open_path_current(&path).unwrap();
    let all_ids = writer.native_import_memory_ids(id).unwrap();
    assert_eq!(all_ids.len(), 4);
    let missing = writer
        .native_import_missing_memory_vectors(id, profile)
        .unwrap();
    assert_eq!(missing.len(), 2);
    for memory in &missing {
        let record = writer
            .read_session()
            .current_memory(*memory)
            .unwrap()
            .record;
        assert_eq!(record.source_time_ns, Some(retry.turns[0].timestamp_ns));
        assert_eq!(record.source_episode_id, Some(pending[1].0));
    }
    let rows = memory_vectors(writer.read_session(), &missing);
    writer
        .publish_native_import_memory_vectors(id, profile, &rows)
        .unwrap();
    use crate::dream_fixed_pool::{
        FixedDreamNext, prepare_fixed_dream, publish_fixed_dream, save_fixed_dream,
    };
    use reliquary_dream::{DreamClassifier, DreamVerifier};
    let new_script = Script::default();
    let run = FixedDreamRun {
        scope: FixedDreamScope::Import(id.clone()),
        profile,
        model: new_script.model(),
        route_policy: [0; 32],
    };
    let excluded = std::collections::BTreeSet::new();
    let mut complete = false;
    for _ in 0..32 {
        let mut owner = DreamOwnerWriter::Rel(&mut writer);
        match prepare_fixed_dream(&mut owner, &run, &all_ids, &excluded).unwrap() {
            FixedDreamNext::Complete => {
                complete = true;
                break;
            }
            FixedDreamNext::Evaluate(work) => {
                work.evaluate(
                    &DreamClassifier::new(new_script.clone()),
                    &DreamVerifier::new(new_script.clone()),
                    8,
                    || false,
                    |id, rows| save_fixed_dream(&mut owner, id, rows),
                )
                .unwrap()
                .unwrap();
            }
            FixedDreamNext::Publish { capture, .. } => {
                assert!(publish_fixed_dream(&mut owner, capture, &excluded, 1003).unwrap());
                settle_fixed_dream(&mut owner, capture, 1004).unwrap();
            }
            FixedDreamNext::Legacy(_) => panic!("unexpected unsettled legacy Dream capture"),
        }
    }
    assert!(complete);
    validate_native_import_postprocessing_plan(&writer, id, &plan).unwrap();
    let late = writer
        .publish_native_import_background_ready(id, [0, 4, 4, 0])
        .unwrap();
    assert_eq!(late.insomnia_completed, 2);
    assert_eq!(late.exceptions.len(), 1);
    assert_eq!(
        writer.read_session().native_import_foreground_receipt(id),
        Some(&receipt)
    );
    // A reopen after native Ready but before managed reconciliation still
    // has the exact late receipt and no chance to replay accepted extraction.
    drop(writer);
    let mut writer = RelWriter::open_path_current(&path).unwrap();
    assert_eq!(
        writer.read_session().native_import_background_receipt(id),
        Some(&late)
    );
    assert!(writer.read_session().native_import_managed_ready(id));
    writer.yield_native_import_background(id, true).unwrap();
    drop(writer);
    let reopened = RelWriter::open_path_current(&path).unwrap();
    assert_eq!(
        reopened.read_session().native_import_foreground_receipt(id),
        Some(&receipt)
    );
    assert!(
        reopened
            .read_session()
            .native_import_background_suspended(id)
    );
    drop(reopened);
    fs::remove_file(path).unwrap();
    fs::remove_file(input).unwrap();
    fs::remove_file(second_path).unwrap();
}
