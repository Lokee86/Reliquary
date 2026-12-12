use super::*;

fn mount_pair(paths: &[PathBuf; 2]) -> (OwnerId, OwnerId, Instance, Instance) {
    let gateway = Gateway::new();
    let [a, b] = paths.each_ref().map(|p| {
        gateway
            .mount_owner_path(p, OwnerKind::Rel, true, None)
            .unwrap()
    });
    let (auth, _) = TrustedHostAdmission::new([
        HostCredentialBinding::new(
            "operator",
            TOKEN,
            [
                OwnerGrant::OperateRel(a),
                OwnerGrant::OperateRel(b),
                OwnerGrant::ManageRel(a),
                OwnerGrant::ManageRel(b),
            ],
        ),
        HostCredentialBinding::new("operator", OTHER, [OwnerGrant::OperateRel(a)]),
    ])
    .install(&gateway)
    .unwrap();
    (
        a,
        b,
        auth.authenticate(TOKEN).unwrap(),
        auth.authenticate(OTHER).unwrap(),
    )
}

fn visible_memory(i: &Instance, owner: OwnerId) -> (String, String, Option<i16>, u64) {
    let page = i
        .inspect_owner(owner, OwnerKind::Rel, &InspectionQuery::Memories, None, 4)
        .unwrap();
    let [InspectionItem::Memory(m)] = page.items.as_slice() else {
        panic!("expected one visible Memory, got {:?}", page.items);
    };
    let detail = i
        .inspect_owner(
            owner,
            OwnerKind::Rel,
            &InspectionQuery::Memory {
                id: reliquary_memory::MemoryId(std::array::from_fn(|j| {
                    u8::from_str_radix(&m.id[j * 2..j * 2 + 2], 16).unwrap()
                })),
                revision: None,
            },
            None,
            1,
        )
        .unwrap();
    let [InspectionItem::Memory(m)] = detail.items.as_slice() else {
        panic!("missing exact Memory");
    };
    (m.id.clone(), m.content.clone(), m.freshness, m.revision)
}

#[test]
fn conversation_moves_round_trip_on_disposable_owners() {
    let fixture = Fixture::start_with(fixture_response);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".test-tmp")
        .join(format!(
            "conversation-moves-{}-{}",
            std::process::id(),
            fixture.listener.port()
        ));
    fs::create_dir_all(&root).unwrap();
    let runtime = configured_fixture(
        &root.join("synthetic.cfg"),
        &format!("http://{}/v1", fixture.listener),
        &[
            (ModelSlot::General, "fixture"),
            (ModelSlot::EntityResolution, "fixture"),
        ],
        true,
    );
    let scope = HermesCopyScope::new("profile".into(), "session".into()).unwrap();
    let paths = [root.join("a.rel"), root.join("b.rel")];
    for p in &paths {
        drop(Rel::create(p).unwrap());
        let mut bytes = fs::read(p).unwrap();
        assert_eq!(bytes[10], 2);
        bytes[10] = 1;
        fs::write(p, bytes).unwrap();
    }
    let (a, b, i, denied) = mount_pair(&paths);
    let first = i
        .stage_native_import(
            a,
            NativeImportPlan::from_hermes_copy(copied(&scope, "branch", "accepted")).unwrap(),
        )
        .unwrap();
    process_copy(&i, a, &runtime, &first.import_id);
    let last = i
        .stage_native_import(
            a,
            NativeImportPlan::from_hermes_copy_extension_with_echo(
                copied(&scope, "branch", "next"),
                first.source_sha256,
                vec![HermesCopiedEcho {
                    message_uid: "next".into(),
                    sequence: 1,
                    timestamp_ns: 2_000_000_125,
                    model_round: 0,
                    kind: HermesCopiedEchoKind::ReasoningSummary {
                        redacted_summary: "Synthetic echo".into(),
                    },
                }],
            )
            .unwrap(),
        )
        .unwrap();
    process_copy(&i, a, &runtime, &last.import_id);
    assert_eq!(i.rel_info(a).unwrap().format, "2.1");
    let original = visible_memory(&i, a);
    let head = last.source_sha256;
    assert!(denied.move_hermes_copy(a, b, &scope, head, "out").is_err());
    assert!(
        i.move_hermes_copy(a, b, &scope, first.source_sha256, "stale")
            .is_err()
    );
    assert!(!paths[0].with_extension("rel.upgrade-2.2").exists());
    let out = i.move_hermes_copy(a, b, &scope, head, "out").unwrap();
    assert_eq!(out.generation, 1);
    assert_eq!(i.rel_info(a).unwrap().format, "2.2");
    assert_eq!(i.rel_info(b).unwrap().format, "2.2");
    assert_eq!(i.move_hermes_copy(a, b, &scope, head, "out").unwrap(), out);
    assert!(
        i.read_hermes_copy_source(a, &scope, head, "next", "next")
            .unwrap()
            .is_none()
    );
    drop((denied, i));
    for p in &paths {
        assert_eq!(fs::read(p).unwrap()[10], 2);
        assert_eq!(
            fs::read(p.with_extension("rel.upgrade-2.2").join("original.rel")).unwrap()[10],
            1
        );
    }
    let (a, b, i, limited) = mount_pair(&paths);
    let arriving = visible_memory(&i, b);
    assert_ne!(arriving.0, original.0);
    assert_eq!((&arriving.1, arriving.2), (&original.1, original.2));
    let moved = i
        .read_hermes_copy_source(b, &scope, out.resulting_head, "accepted", "next")
        .unwrap()
        .unwrap();
    assert_eq!(moved.len(), 2);
    assert_eq!(moved[1].echo.len(), 1);
    let rewind = i
        .apply_hermes_copy_source_change(
            b,
            &scope,
            out.resulting_head,
            "rewind",
            HermesCopySourceChange::Rewind {
                last_surviving_message_uid: Some("accepted".into()),
            },
        )
        .unwrap()
        .resulting_head_sha256
        .unwrap();
    let replacement = i
        .stage_native_import(
            b,
            NativeImportPlan::from_hermes_copy_extension(
                copied(&scope, "branch", "replacement"),
                rewind,
            )
            .unwrap(),
        )
        .unwrap();
    process_copy(&i, b, &runtime, &replacement.import_id);
    let back = i
        .move_hermes_copy(b, a, &scope, replacement.source_sha256, "back")
        .unwrap();
    assert_eq!(back.generation, 2);
    drop((i, limited));
    let (a, b, i, limited) = mount_pair(&paths);
    let returned = visible_memory(&i, a);
    assert_eq!(returned.0, original.0);
    assert_eq!(returned.1, original.1);
    assert_eq!(returned.3, original.3 + 1);
    let rows = i
        .read_hermes_copy_source(a, &scope, back.resulting_head, "accepted", "replacement")
        .unwrap()
        .unwrap();
    assert_eq!(rows.len(), 2);
    assert!(
        i.read_hermes_copy_source(a, &scope, head, "next", "next")
            .unwrap()
            .is_none()
    );
    assert!(
        i.read_hermes_copy_source(
            b,
            &scope,
            replacement.source_sha256,
            "replacement",
            "replacement"
        )
        .unwrap()
        .is_none()
    );
    assert!(i.move_hermes_copy(a, b, &scope, head, "new-id").is_err());
    assert!(
        i.tombstone_hermes_copy(a, &scope, back.resulting_head)
            .unwrap()
    );
    assert!(
        i.read_hermes_copy_source(a, &scope, back.resulting_head, "accepted", "accepted")
            .unwrap()
            .is_none()
    );
    drop((i, limited));
    for path in paths {
        assert_eq!(Rel::verify(path).unwrap().format, "2.2");
    }
    fs::remove_dir_all(root).unwrap();
}

#[test]
fn staged_conversation_moves_without_model_and_finishes_after_reopen() {
    let fixture = Fixture::start_with(fixture_response);
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join(".test-tmp")
        .join(format!(
            "unfinished-{}-{}",
            std::process::id(),
            fixture.listener.port()
        ));
    fs::create_dir_all(&root).unwrap();
    let paths = [root.join("a.rel"), root.join("b.rel")];
    for path in &paths {
        drop(Rel::create(path).unwrap());
        let mut bytes = fs::read(path).unwrap();
        bytes[10] = 1;
        fs::write(path, bytes).unwrap();
    }
    let scope = HermesCopyScope::new("profile".into(), "session".into()).unwrap();
    let (a, b, i, other) = mount_pair(&paths);
    let first = i
        .stage_native_import(
            a,
            NativeImportPlan::from_hermes_copy(copied(&scope, "branch", "accepted")).unwrap(),
        )
        .unwrap();
    let moved = i
        .move_hermes_copy(a, b, &scope, first.source_sha256, "offline")
        .unwrap();
    assert_eq!(
        i.move_hermes_copy(a, b, &scope, first.source_sha256, "offline")
            .unwrap(),
        moved
    );
    assert_eq!(i.processing_status(b, None).unwrap().pending, 1);
    drop((i, other));
    let (a, b, i, other) = mount_pair(&paths);
    assert_eq!(i.processing_status(a, None).unwrap().unfinished(), 0);
    assert_eq!(i.processing_status(b, None).unwrap().pending, 1);
    assert!(
        i.read_hermes_copy_source(a, &scope, first.source_sha256, "accepted", "accepted")
            .unwrap()
            .is_none()
    );
    let runtime = configured_fixture(
        &root.join("synthetic.cfg"),
        &format!("http://{}/v1", fixture.listener),
        &[
            (ModelSlot::General, "fixture"),
            (ModelSlot::EntityResolution, "fixture"),
        ],
        true,
    );
    let report = i
        .process_and_drain(
            b,
            &runtime,
            ProcessOptions {
                import_id: None,
                destination: None,
                max_episodes: 2,
            },
        )
        .unwrap();
    assert_eq!(report.state, ProcessingState::Ready, "{report:?}");
    assert_eq!(i.processing_status(b, None).unwrap().complete, 1);
    let original = visible_memory(&i, b);
    i.move_hermes_copy(b, a, &scope, moved.resulting_head, "return")
        .unwrap();
    drop((i, other));
    let (a, _, i, other) = mount_pair(&paths);
    assert_eq!(original.1, visible_memory(&i, a).1);
    assert_eq!(i.processing_status(a, None).unwrap().unfinished(), 0);
    drop((i, other));
    fs::remove_dir_all(root).unwrap();
}
