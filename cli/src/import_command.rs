use super::*;
use crate::local_host::{LocalHost, RelAccess};
use reliquary_memory::{NativeImportFormat, NativeImportPlan, NativeImportWindow};

pub(crate) fn run(args: &[String]) -> Result<Value, ProductError> {
    validate_options(
        args,
        1,
        &[
            ("--source", false),
            ("--format", false),
            ("--start", false),
            ("--end", false),
            ("--phy", false),
            ("--config", false),
            ("--process", false),
            ("--profile-dir", false),
            ("--managed", false),
            ("--perception", false),
            ("--ego", false),
            ("--wait-seconds", false),
            ("--dry-run", false),
        ],
    )?;
    let format = match required_option(args, "--format")? {
        "chatgpt" => NativeImportFormat::ChatGpt,
        "normalized" => NativeImportFormat::Normalized,
        _ => return Err(invalid("--format must be chatgpt or normalized")),
    };
    let window = match (option(args, "--start"), option(args, "--end")) {
        (Some(start), Some(end)) => Some(
            NativeImportWindow::from_rfc3339(start, end)
                .map_err(|error| invalid(error.to_string()))?,
        ),
        (None, None) => None,
        _ => return Err(invalid("--start and --end must be used together")),
    };
    let process = args.iter().any(|arg| arg == "--process");
    let dry_run = args.iter().any(|arg| arg == "--dry-run");
    if process && dry_run {
        return Err(invalid("--dry-run and --process cannot be combined"));
    }
    let lifecycle_plan = crate::import_lifecycle_command::selected_plan(args);
    if !process
        && (lifecycle_plan.perception
            || lifecycle_plan.ego
            || option(args, "--profile-dir").is_some())
    {
        return Err(invalid("managed or profile options require --process"));
    }
    if (lifecycle_plan.perception || lifecycle_plan.ego) && option(args, "--phy").is_none() {
        return Err(invalid("managed import requires --phy"));
    }
    let managed_wait = number_option::<u64>(args, "--wait-seconds")?;
    if managed_wait.is_some_and(|wait| !(1..=86400).contains(&wait))
        || (managed_wait.is_some() && !process)
    {
        return Err(invalid(
            "--wait-seconds requires --process and a value from 1 to 86400",
        ));
    }
    let configured = if process {
        Some(operational::runtime(operational::config_path(args))?)
    } else {
        if option(args, "--config").is_some() {
            return Err(invalid("import configuration options require --process"));
        }
        None
    };
    let plan = NativeImportPlan::from_path(required_option(args, "--source")?, format, window)?;
    let coverage = plan.coverage().clone();
    let source_sha256 = hex(&plan.source_sha256());
    if dry_run {
        let owner = rel_file::read(&args[0], |rel| Ok(rel.owner_id()))?;
        if let Some(path) = option(args, "--phy") {
            Phylactery::open(path)?;
        }
        return Ok(
            json!({"operation":"import_plan","import_id":plan.import_id(owner),
            "source_sha256":source_sha256,"coverage":coverage}),
        );
    }
    let host = LocalHost::open(
        &args[0],
        option(args, "--phy"),
        if lifecycle_plan.perception {
            RelAccess::Managed
        } else {
            RelAccess::Operate
        },
    )?;
    eprintln!("{}", json!({"operation":"import_plan","coverage":coverage}));
    let staged = host.instance.stage_native_import(host.rel, plan)?;
    let processing = configured.as_ref().map(|runtime| {
        match crate::import_lifecycle_command::run_staged(
            &host,
            runtime,
            &staged.import_id,
            lifecycle_plan,
            &crate::import_lifecycle_command::profile_path(args),
            false,
            managed_wait,
        ) {
            Ok(result) => result,
            Err(error) => json!({"ok":false,"error":error_json(&error)}),
        }
    });
    let ok = processing
        .as_ref()
        .is_none_or(|result| result["ok"] == true);
    Ok(json!({
        "operation":"import",
        "ok":ok,
        "import_id":staged.import_id,
        "source_sha256":source_sha256,
        "coverage":coverage,
        "staged":{
            "receipt_digest":hex(&staged.receipt_digest),
            "already_staged":staged.already_staged,
            "already_completed":staged.already_completed,
            "turns_imported":staged.turns_imported,
            "turns_already_present":staged.turns_already_present,
            "echo_imported":staged.echo_imported,
            "echo_already_present":staged.echo_already_present,
        },
        "processing":processing
    }))
}
