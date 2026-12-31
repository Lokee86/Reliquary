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
