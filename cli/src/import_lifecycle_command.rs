use super::*;
use crate::local_host::{LocalHost, RelAccess};
use reliquary_memory::{
    ConfiguredRuntime, ImportLifecycle, ImportLifecycleDisposition, ImportLifecyclePlan,
    ImportLifecycleRequest,
};
use std::{
    path::PathBuf,
    time::{Duration, Instant},
};

pub(crate) fn selected_plan(args: &[String]) -> ImportLifecyclePlan {
    let has = |command: &str| args.iter().any(|arg| arg == command);
    ImportLifecyclePlan {
        perception: has("--managed") || has("--perception"),
        ego: has("--managed") || has("--ego"),
    }
}

pub(crate) fn profile_path(args: &[String]) -> PathBuf {
    if let Some(path) = option(args, "--profile-dir") {
        return PathBuf::from(path);
    }
    let config = Path::new(operational::config_path(args));
    config
        .parent()
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or(Path::new("."))
        .join(".reliquary-import-state")
}

pub(crate) fn run(args: &[String]) -> Result<Value, ProductError> {
    validate_options(
        args,
        2,
        &[
            ("--import", false),
            ("--phy", false),
            ("--config", false),
            ("--profile-dir", false),
            ("--managed", false),
            ("--perception", false),
            ("--ego", false),
            ("--resume-paused", false),
            ("--lifecycle-status", false),
            ("--background", false),
            ("--wait-seconds", false),
        ],
    )?;
    let id = required_option(args, "--import")?;
    let plan = selected_plan(args);
    let host = LocalHost::open(
        &args[1],
        option(args, "--phy"),
        if plan.perception {
            RelAccess::Managed
        } else {
            RelAccess::Operate
        },
    )?;
    let path = profile_path(args);
    if args.iter().any(|arg| arg == "--lifecycle-status") {
        if !path.exists() {
            return Ok(json!({"operation":"import_lifecycle_status","status":null}));
        }
        let lifecycle = ImportLifecycle::new(path)?;
        let status = lifecycle.status(
            &host.instance,
            &ImportLifecycleRequest {
                owner: host.rel,
                import_id: id.into(),
                destination: host.phy,
                plan,
                resume_paused: false,
            },
        )?;
        return Ok(
            json!({"operation":"import_lifecycle_status","status":status,"insomnia":host.instance.processing_status(host.rel,Some(id))?,"import":host.instance.native_import_status(host.rel,id)?,"native_foreground":host.instance.native_import_foreground_receipt(host.rel,id,host.phy)?}),
        );
    }
    let runtime = operational::runtime(operational::config_path(args))?;
    run_selected(
        &host,
        &runtime,
        id,
        plan,
        &path,
        args.iter().any(|arg| arg == "--resume-paused"),
        number_option::<u64>(args, "--wait-seconds")?,
        args.iter().any(|arg| arg == "--background"),
    )
}

pub(crate) fn run_staged(
    host: &LocalHost,
    runtime: &ConfiguredRuntime,
    id: &str,
    plan: ImportLifecyclePlan,
    path: &Path,
    resume_paused: bool,
    wait_seconds: Option<u64>,
) -> Result<Value, ProductError> {
    run_selected(
        host,
        runtime,
        id,
        plan,
        path,
        resume_paused,
        wait_seconds,
        false,
    )
}

fn run_selected(
    host: &LocalHost,
    runtime: &ConfiguredRuntime,
    id: &str,
    plan: ImportLifecyclePlan,
    path: &Path,
    resume_paused: bool,
    wait_seconds: Option<u64>,
    background: bool,
) -> Result<Value, ProductError> {
    let lifecycle = ImportLifecycle::new(path)?
        .with_managed_wait(Duration::from_secs(wait_seconds.unwrap_or(86400)))?;
    let request = ImportLifecycleRequest {
        owner: host.rel,
        import_id: id.into(),
        destination: host.phy,
        plan,
        resume_paused,
    };
    let interrupt = interruption::InterruptGuard::install()?;
    let mut last = None;
    let mut last_report = None;
    let mut when = Instant::now();
    let mut observe =
        |status: &reliquary_memory::ImportLifecycleStatus,
         processing: Option<&reliquary_memory::ProcessingReport>,
         managed: Option<&reliquary_memory::ManagedAuditStatus>| {
            if let Some(report) = processing {
                last_report = Some(report.clone());
            }
            let current = (
                status.phase,
                status.disposition,
                status
                    .background
                    .as_ref()
                    .map(|tail| (tail.phase, tail.disposition)),
            );
            if last != Some(current) || when.elapsed() >= Duration::from_secs(1) {
                eprintln!(
                    "{}",
                    json!({"operation":"import_lifecycle_progress","status":status,"processing":processing,"managed":managed})
                );
                last = Some(current);
                when = Instant::now();
            }
        };
    let result = if background {
        lifecycle.run_background(
            &host.gateway,
            &host.instance,
            runtime,
            &request,
            interrupt.flag(),
            &mut observe,
        )?
    } else {
        lifecycle.run(
            &host.gateway,
            &host.instance,
            runtime,
            &request,
            interrupt.flag(),
            &mut observe,
        )?
    };
    let ok = if background {
        result
            .background
            .as_ref()
            .is_some_and(|tail| tail.disposition == ImportLifecycleDisposition::Complete)
    } else {
        result.disposition == ImportLifecycleDisposition::Complete
    };
    Ok(
        json!({"operation":if background {"import_background"} else {"process"},"until":"ready","import_id":id,"ok":ok,"status":result,"report":last_report,"native_foreground":host.instance.native_import_foreground_receipt(host.rel,id,host.phy)?,
        "insomnia":host.instance.processing_status(host.rel,Some(id))?}),
    )
}
