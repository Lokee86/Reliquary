use super::*;

pub(super) fn create(args: &[String], mut input: impl BufRead) -> Result<Value, ProductError> {
    validate_options(args, 1, &[("--passphrase", false), ("--stdin", false)])?;
    let stdin = args.iter().any(|arg| arg == "--stdin");
    let rel = if args.iter().any(|arg| arg == "--passphrase") {
        Rel::create_with_passphrase(&args[0], &rel_file::passphrase(&mut input, stdin, true)?)?
    } else {
        if stdin {
            return Err(invalid("--stdin requires --passphrase"));
        }
        Rel::create(&args[0])?
    };
    Ok(json!({"operation":"create","owner":rel.info()?}))
}

pub(super) fn encrypt(args: &[String], mut input: impl BufRead) -> Result<Value, ProductError> {
    validate_options(args, 2, &[("--stdin", false)])?;
    let secret = rel_file::passphrase(&mut input, args.len() == 3, true)?;
    let rel = Rel::encrypt_copy(&args[0], &args[1], &secret)?;
    Ok(json!({"operation":"encrypt","owner":rel.info()?}))
}

pub(super) fn info(
    args: &[String],
    verify: bool,
    mut input: impl BufRead,
) -> Result<Value, ProductError> {
    validate_options(
        args,
        1,
        if verify {
            &[("--stdin", false)]
        } else {
            &[("--unlock", false), ("--stdin", false)]
        },
    )?;
    let unlock = args.iter().any(|arg| arg == "--unlock");
    let stdin = args.iter().any(|arg| arg == "--stdin");
    let path = Path::new(&args[0]);
    if (verify || unlock) && rel_file::has_passphrase(path) {
        let passphrase = rel_file::passphrase(&mut input, stdin, false)?;
        let owner = if verify {
            Rel::open_with_passphrase(path, &passphrase)?.info()?
        } else {
            Rel::read_with_passphrase(path, &passphrase, |read| read.info())?
        };
        let operation = if verify { "verify" } else { "info" };
        return Ok(json!({"operation":operation,"verified":verify,"owner":owner}));
    }
    if unlock || stdin {
        return Err(invalid("unlock options require a passphrase-protected REL"));
    }
    if verify {
        return Ok(json!({"operation":"verify","verified":true,"owner":Rel::verify(&args[0])?}));
    }
    match Rel::read(&args[0], |owner| owner.info()) {
        Ok(info) => Ok(json!({"operation":"info","verified":false,"owner":info})),
        Err(error)
            if matches!(
                error.kind(),
                reliquary_memory::ProductErrorKind::Unauthorized
                    | reliquary_memory::ProductErrorKind::WriterUnavailable
            ) =>
        {
            if let Ok(Some(protection)) = Rel::protected_info(&args[0]) {
                Ok(
                    json!({"operation":"info","verified":false,"status":"locked","protection":protection}),
                )
            } else {
                Err(error)
            }
        }
        Err(error) => Err(error),
    }
}

pub(super) fn repair_passphrase_tail(
    args: &[String],
    mut input: impl BufRead,
) -> Result<Value, ProductError> {
    validate_options(args, 1, &[("--stdin", false)])?;
    let passphrase = rel_file::passphrase(&mut input, args.len() == 2, false)?;
    let changed = Rel::repair_tail_with_passphrase(&args[0], &passphrase)?;
    Ok(json!({"operation":"repair-tail","changed":changed}))
}

pub(super) fn history(args: &[String]) -> Result<Value, reliquary_memory::ProductError> {
    if args.first().map(String::as_str) == Some("archive") {
        validate_options(args, 2, &[("--offset", false), ("--limit", false)])?;
        let offset = option(args, "--offset")
            .unwrap_or("0")
            .parse()
            .map_err(|_| invalid("offset must be an unsigned integer"))?;
        let limit = option(args, "--limit")
            .unwrap_or("128")
            .parse()
            .map_err(|_| invalid("limit must be an unsigned integer"))?;
        return Ok(
            json!({"operation":"history_archive","page":rel_file::read(&args[1], |owner| owner.conversations(offset, limit))?}),
        );
    }
    if args.first().map(String::as_str) == Some("proof") {
        if args.len() < 2 {
            return Err(invalid("history proof requires PATH"));
        }
        validate_options(args, 2, &[])?;
        return Ok(
            json!({"operation":"history_proof","proof":rel_file::read(&args[1], |owner| owner.current_historical_proof())?}),
        );
    }
    memory_history(args, false)
}

pub(super) fn memory_history(args: &[String], phy: bool) -> Result<Value, ProductError> {
    if args.len() < 3 || (args[0] != "memory" && args[0] != "history") {
        return Err(invalid("history requires memory, archive, or proof"));
    }
    validate_options(args, 3, &[("--cut", false)])?;
    let id = MemoryId(parse_hex::<32>(&args[2], "Memory ID")?);
    let cut = number_option(args, "--cut")?;
    let lookup = if phy {
        let owner = Phylactery::open(&args[1])?;
        match cut {
            Some(version) => owner.memory_history_at_cut(id, version)?,
            None => owner.memory_history(id)?,
        }
    } else {
        rel_file::read(&args[1], |owner| match cut {
            Some(version) => owner.memory_history_at_cut(id, version),
            None => owner.memory_history(id),
        })?
    };
    let result = match lookup {
        MemoryHistoryLookup::Unavailable { .. } => {
            json!({"status":"unavailable","memory_id":args[2]})
        }
        MemoryHistoryLookup::Found(read) => json!({
            "status":match read.status { MemoryHistoryStatus::Available => "available", MemoryHistoryStatus::Tombstoned(_) => "tombstoned" },
            "memory_id":args[2], "revisions":read.history.revisions.len(),
            "payloads_available":read.history.revisions.iter().filter(|revision| matches!(revision.payload, reliquary_memory::PayloadState::Available(_))).count()
        }),
    };
    Ok(json!({"operation":"history_memory","result":result}))
}
pub(super) fn rewrite(args: &[String]) -> Result<Value, reliquary_memory::ProductError> {
    validate_options(
        args,
        2,
        &[
            ("--policy", false),
            ("--dry-run", false),
            ("--profile", true),
            ("--include-memory", true),
            ("--exclude-memory", true),
        ],
    )?;
    let policy_path =
        option(args, "--policy").ok_or_else(|| invalid("rewrite requires --policy FILE"))?;
    let mut policy: RewritePolicy = serde_json::from_slice(&fs::read(policy_path)?)
        .map_err(|error| invalid(format!("invalid rewrite policy: {error}")))?;
    let profiles = repeated_options(args, "--profile");
    if !profiles.is_empty() {
        policy.profile_ids = profiles
            .iter()
            .map(|id| parse_hex::<32>(id, "profile ID"))
            .collect::<Result<_, _>>()?;
    }
    let included = repeated_options(args, "--include-memory");
    if !included.is_empty() {
        policy.memories.include = included
            .iter()
            .map(|id| parse_hex::<32>(id, "Memory ID"))
            .collect::<Result<_, _>>()?;
    }
    let excluded = repeated_options(args, "--exclude-memory");
    if !excluded.is_empty() {
        policy.memories.exclude = excluded
            .iter()
            .map(|id| parse_hex::<32>(id, "Memory ID"))
            .collect::<Result<_, _>>()?;
    }
    let rel = Rel::open(&args[0])?;
    let plan = rel.plan_rewrite(policy)?;
    if args.iter().any(|arg| arg == "--dry-run") {
        return Ok(json!({"operation":"rewrite_plan","dry_run":true,"plan":plan}));
    }
    let report = execute_rewrite(&plan, &args[0], &args[1])?;
    Ok(
        json!({"operation":"rewrite","source_owner_id":hex(&report.source_owner_id),"destination_owner_id":hex(&report.destination_owner_id),"retained_memories":report.retained_memories,"retained_revisions":report.retained_revisions,"retained_tombstones":report.retained_tombstones,"output_bytes":report.output_bytes}),
    )
}
pub(super) fn prune(args: &[String]) -> Result<Value, reliquary_memory::ProductError> {
    if args.len() < 4 || args[3..].iter().any(|item| item.starts_with('-')) {
        return Err(invalid(
            "prune requires a domain, source, destination, and non-option targets",
        ));
    }
    let plan = VerifiedCopyPlan::prepare(&args[1])?;
    match args[0].as_str() {
        "memory" => {
            let ids = args[3..]
                .iter()
                .map(|id| parse_hex::<32>(id, "Memory ID").map(MemoryId))
                .collect::<Result<Vec<_>, _>>()?;
            let report = prune_memory_copy(&plan, &args[1], &args[2], &ids)?;
            Ok(
                json!({"operation":"prune_memory","owner_id":hex(&report.owner_id),"pruned_memories":report.pruned_memories,"source_bytes":report.source_bytes,"transformed_bytes":report.transformed_bytes}),
            )
        }
        "archive" => {
            let report = prune_archive_copy(&plan, &args[1], &args[2], &args[3..])?;
            Ok(
                json!({"operation":"prune_archive","owner_id":hex(&report.owner_id),"pruned_conversations":report.pruned_conversations,"pruned_turns":report.pruned_turns,"source_bytes":report.source_bytes,"transformed_bytes":report.transformed_bytes}),
            )
        }
        "entity" => {
            let ids = args[3..]
                .iter()
                .map(|id| parse_hex::<32>(id, "Entity ID").map(EntityId))
                .collect::<Result<Vec<_>, _>>()?;
            let report = prune_entity_descriptions_copy(&plan, &args[1], &args[2], &ids)?;
            Ok(
                json!({"operation":"prune_entity","owner_id":hex(&report.owner_id),"pruned_entities":report.pruned_entities,"pruned_descriptions":report.pruned_descriptions,"source_bytes":report.source_bytes,"transformed_bytes":report.transformed_bytes}),
            )
        }
        "relationship" => {
            let ids = args[3..]
                .iter()
                .map(|id| parse_hex::<32>(id, "Relationship ID").map(RelationshipId))
                .collect::<Result<Vec<_>, _>>()?;
            let report = prune_relationship_descriptions_copy(&plan, &args[1], &args[2], &ids)?;
            Ok(
                json!({"operation":"prune_relationship","owner_id":hex(&report.owner_id),"pruned_relationships":report.pruned_relationships,"pruned_descriptions":report.pruned_descriptions,"source_bytes":report.source_bytes,"transformed_bytes":report.transformed_bytes}),
            )
        }
        _ => Err(invalid(
            "supported prune domains are memory, archive, entity and relationship",
        )),
    }
}
pub(super) fn repair(args: &[String]) -> Result<Value, reliquary_memory::ProductError> {
    validate_options(args, 2, &[("--keep-profile", true)])?;
    let profiles = repeated_options(args, "--keep-profile")
        .into_iter()
        .map(|id| parse_hex::<32>(id, "profile ID").map(CompatibilityProfileId))
        .collect::<Result<Vec<_>, _>>()?;
    if profiles.is_empty() {
        return Err(invalid("repair requires at least one --keep-profile ID"));
    }
    let plan = plan_profile_repair(&args[0], &profiles)?;
    let report = execute_profile_repair(&plan, &args[0], &args[1])?;
    Ok(
        json!({"operation":"repair","owner_id":hex(&report.owner_id),"retired_profiles":report.retired.iter().map(|id|hex(&id.0)).collect::<Vec<_>>(),"evidence_digest":hex(&report.evidence_digest)}),
    )
}
pub(super) fn reclaim(args: &[String]) -> Result<Value, reliquary_memory::ProductError> {
    if args.len() < 2 {
        return Err(invalid("reclaim requires SOURCE DESTINATION"));
    }
    validate_options(args, 2, &[])?;
    let plan = VerifiedCopyPlan::prepare(&args[0])?;
    let report = reclaim_storage_copy(&plan, &args[0], &args[1])?;
    Ok(
        json!({"operation":"reclaim","removed_frames":report.removed_frames,"source_bytes":report.source_bytes,"candidate_bytes":report.candidate_bytes}),
    )
}
pub(super) fn reconcile(args: &[String]) -> Result<Value, reliquary_memory::ProductError> {
    if args.len() < 3 {
        return Err(invalid("reconcile requires LEFT RIGHT DESTINATION"));
    }
    validate_options(args, 3, &[])?;
    Ok(json!({"operation":"reconcile","report":reconcile_rel(&args[0], &args[1], &args[2])?}))
}
