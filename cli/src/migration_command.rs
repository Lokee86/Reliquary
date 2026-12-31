use super::*;
use crate::local_host::{LocalHost, RelAccess};
use reliquary_memory::MAX_MEM0_EXPORT_BYTES;
use std::io::Read;

fn read_bounded(path: &str) -> Result<Vec<u8>, ProductError> {
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_MEM0_EXPORT_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_MEM0_EXPORT_BYTES {
        return Err(invalid("migration input exceeds bounded size"));
    }
    Ok(bytes)
}

pub(crate) fn run(args: &[String]) -> Result<Value, ProductError> {
    validate_options(
        args,
        1,
        &[
            ("--source", false),
            ("--mapping", false),
            ("--format", false),
            ("--phy", false),
            ("--apply", false),
            ("--dry-run", false),
            ("--stage-rel", false),
            ("--stage-phy", false),
            ("--staged", false),
            ("--accept-linked-erasure-hold", false),
            ("--config", false),
            ("--as-of", false),
        ],
    )?;
    if required_option(args, "--format")? != "mem0" {
        return Err(invalid("migration format must be mem0"));
    }
    let apply = args.iter().any(|arg| arg == "--apply");
    if apply && args.iter().any(|arg| arg == "--dry-run") {
        return Err(invalid("--apply cannot be combined with --dry-run"));
    }
    let source = read_bounded(required_option(args, "--source")?)?;
    let mapping = read_bounded(required_option(args, "--mapping")?)?;
    let stage_rel = option(args, "--stage-rel");
    let stage_phy = option(args, "--stage-phy");
    if stage_rel.is_some() && args.iter().any(|arg| arg == "--dry-run") {
        return Err(invalid(
            "--dry-run cannot be combined with staged copy creation",
        ));
    }
    if !apply
        && args.iter().any(|arg| {
            matches!(
                arg.as_str(),
                "--staged" | "--accept-linked-erasure-hold" | "--config" | "--as-of"
            )
        })
    {
        return Err(invalid("staged apply policy options require --apply"));
    }
    if stage_rel.is_some() && stage_rel == stage_phy {
        return Err(invalid("REL and PHY staging destinations must differ"));
    }
    if stage_phy.is_some() && (stage_rel.is_none() || option(args, "--phy").is_none()) {
        return Err(invalid("--stage-phy requires --stage-rel and --phy"));
    }
    if apply {
        if stage_rel.is_some()
            || stage_phy.is_some()
            || !args.iter().any(|a| a == "--staged")
            || !args.iter().any(|a| a == "--accept-linked-erasure-hold")
        {
            return Err(invalid(
                "foreign apply requires separate staged 2.3 paths, --staged and --accept-linked-erasure-hold",
            ));
        }
        let as_of = required_option(args, "--as-of")?;
        if !reliquary_memory::is_foreign_staged_owner(
            std::path::Path::new(&args[0]),
            reliquary_memory::OwnerKind::Rel,
        )? {
            return Err(invalid("REL is not an explicitly staged 2.3 copy"));
        }
        if let Some(phy) = option(args, "--phy") {
            if !reliquary_memory::is_foreign_staged_owner(
                std::path::Path::new(phy),
                reliquary_memory::OwnerKind::Phylactery,
            )? {
                return Err(invalid("PHY is not an explicitly staged 2.3 copy"));
            }
        }
        let runtime = crate::operational::runtime(crate::operational::config_path(args))?;
        let host = LocalHost::open(&args[0], option(args, "--phy"), RelAccess::Manage)?;
        // A conservative UTF-8 byte upper bound; no claim of tokenizer
        // accuracy. The configured API can supply an actual tokenizer.
        let count = |s: &str| s.len() as u64;
        let outcome = host.instance.migrate_mem0_configured(
            host.rel,
            host.phy,
            &source,
            &mapping,
            &runtime,
            as_of,
            crate::local_host::now_ns()?,
            &count,
            true,
        )?;
        return Ok(
            json!({"operation":"mem0_migration","mode":"staged_apply","ok":outcome.iter().all(|batch|batch.held.is_none()),"cohorts":outcome,"foreign_authority":"unknown","linked_derived_erasure":"held","native_identity_assertions":false}),
        );
    }
    if let Some(path) = stage_rel {
        let host = LocalHost::open(&args[0], option(args, "--phy"), RelAccess::View)?;
        let report = host
            .instance
            .migrate_mem0(host.rel, host.phy, &source, &mapping, false)?;
        drop(host);
        if report.conflicts > 0 || report.unmapped > 0 || report.unsupported > 0 {
            return Err(invalid("resolve foreign preview conflicts before staging"));
        }
        if report.phy.planned > 0 && stage_phy.is_none() {
            return Err(invalid("private rows require an explicit staged PHY copy"));
        }
        if std::path::Path::new(path).exists()
            || stage_phy.is_some_and(|p| std::path::Path::new(p).exists())
        {
            return Err(invalid("staged output already exists"));
        }
        reliquary_memory::prepare_foreign_owner_copy(
            std::path::Path::new(&args[0]),
            std::path::Path::new(path),
            reliquary_memory::OwnerKind::Rel,
        )?;
        if let Some(phy_path) = stage_phy {
            reliquary_memory::prepare_foreign_owner_copy(
                std::path::Path::new(required_option(args, "--phy")?),
                std::path::Path::new(phy_path),
                reliquary_memory::OwnerKind::Phylactery,
            )?;
        }
        return Ok(
            json!({"operation":"mem0_migration","mode":"stage_copy","ok":true,"staged_rel":path,"staged_phy":stage_phy,"result":report}),
        );
    }
    let host = LocalHost::open(
        &args[0],
        option(args, "--phy"),
        if apply {
            RelAccess::Manage
        } else {
            RelAccess::View
        },
    )?;
    let report = host
        .instance
        .migrate_mem0(host.rel, host.phy, &source, &mapping, apply)?;
    Ok(
        json!({"operation":"mem0_migration", "mode":if apply {"apply"} else {"preview"},
        "ok":report.conflicts == 0, "result":report}),
    )
}
