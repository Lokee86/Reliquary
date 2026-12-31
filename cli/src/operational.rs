use super::*;
use crate::local_host::{LocalHost, RelAccess};
use reliquary_memory::{
    ConfiguredRuntime, ConfiguredRuntimeError, ImportStage, LiveProcessingSelection,
    MasterKeyError, ProcessOptions, ProcessingState, StageState,
};

const PROCESS_OPTIONS: &[(&str, bool)] = &[
    ("--import", false),
    ("--until", false),
    ("--max-episodes", false),
    ("--manual-system", false),
    ("--phy", false),
    ("--config", false),
    ("--wait", false),
];

pub(crate) const DEFAULT_CONFIG: &str = "reliquary.cfg";

pub(crate) fn config_path(args: &[String]) -> &str {
    option(args, "--config").unwrap_or(DEFAULT_CONFIG)
}

pub(crate) fn config_error(error: ConfiguredRuntimeError) -> ProductError {
    let kind = match error {
        ConfiguredRuntimeError::Io(_)
        | ConfiguredRuntimeError::Write(_)
        | ConfiguredRuntimeError::MasterKey(MasterKeyError::WriteRejected) => ProductErrorKind::Io,
        ConfiguredRuntimeError::Invalid { .. } => ProductErrorKind::InvalidInput,
        ConfiguredRuntimeError::Credential { .. }
        | ConfiguredRuntimeError::MasterKey(
            MasterKeyError::Missing
            | MasterKeyError::InvalidMaterial
            | MasterKeyError::Changed
            | MasterKeyError::Migration(_),
        ) => ProductErrorKind::Unauthorized,
        _ => ProductErrorKind::Unavailable,
    };
    ProductError::new(kind, error.to_string())
}

pub(crate) fn runtime(path: &str) -> Result<ConfiguredRuntime, ProductError> {
    ConfiguredRuntime::from_path(path).map_err(config_error)
}

pub(crate) fn optional_runtime(args: &[String]) -> Result<Option<ConfiguredRuntime>, ProductError> {
    match option(args, "--config") {
        Some(path) => runtime(path).map(Some),
        None => match ConfiguredRuntime::from_path(DEFAULT_CONFIG) {
            Ok(runtime) => Ok(Some(runtime)),
            Err(ConfiguredRuntimeError::Io(std::io::ErrorKind::NotFound)) => Ok(None),
            Err(error) => Err(config_error(error)),
        },
    }
}

pub(crate) fn process(args: &[String]) -> Result<Value, ProductError> {
    let options = [PROCESS_OPTIONS, &[("--live-status", false)]].concat();
    validate_options(args, 1, &options)?;
    process_from_args(&args[0], args, None, None)
}

pub(crate) fn work(args: &[String]) -> Result<Value, ProductError> {
    match args.first().map(String::as_str) {
        Some("status") => {
            validate_options(args, 2, &[("--import", false)])?;
            let host = LocalHost::open(&args[1], None, RelAccess::View)?;
            let status = host
                .instance
                .processing_status(host.rel, option(args, "--import"))?;
            let imports = if let Some(id) = option(args, "--import") {
                host.instance
                    .native_import_status(host.rel, id)?
                    .into_iter()
                    .collect()
            } else {
                host.instance.native_import_statuses(host.rel)?
            };
            Ok(
                json!({"operation":"work_status","import_id":option(args,"--import"),"insomnia":status,"imports":imports}),
            )
        }
        Some("lifecycle") => crate::import_lifecycle_command::run(args),
        Some("close") => {
            validate_options(args, 2, &[("--import", false), ("--stage", false)])?;
            let id = required_option(args, "--import")?;
            if required_option(args, "--stage")? != "archive" {
                return Err(invalid(
                    "only --stage archive is supported before semantic processing",
                ));
            }
            let host = LocalHost::open(&args[1], None, RelAccess::Operate)?;
            let changed = host
                .instance
                .close_native_import_archive_stage(host.rel, id)?;
            let status = host.instance.native_import_status(host.rel, id)?;
            Ok(
                json!({"operation":"work_close","import_id":id,"stage":"archive","changed":changed,"import":status}),
            )
        }
        Some("resume") => {
            let options = [
                PROCESS_OPTIONS,
                &[
                    ("--episode", false),
                    ("--live-status", false),
                    ("--saved-only", false),
                ],
            ]
            .concat();
            validate_options(args, 2, &options)?;
            let target = if option(args, "--import").is_some() {
                "ready"
            } else {
                "idle"
            };
            process_from_args(&args[1], args, Some(target), None)
        }
        Some("stop") => {
            validate_options(args, 2, &[("--import", false)])?;
            Err(ProductError::new(
                ProductErrorKind::Unsupported,
                "this local invocation has no control channel for another process; stop the owning process",
            ))
        }
        _ => Err(invalid(
            "work requires status, close, resume, lifecycle, or stop",
        )),
    }
}

pub(crate) fn stage(family: &str, args: &[String]) -> Result<Value, ProductError> {
    let operation = args.first().map(String::as_str).unwrap_or_default();
    match (family, operation) {
        ("vectors", "build") if option(args, "--import").is_none() => {
            validate_options(args, 2, &[("--config", false), ("--limit", false)])?;
            let runtime = runtime(config_path(args))?;
            let limit = number_option(args, "--limit")?.unwrap_or(128);
            let host = LocalHost::open(&args[1], None, RelAccess::Operate)?;
            let coverage = host.instance.build_vectors(host.rel, &runtime, limit)?;
            Ok(json!({"operation":"vectors_build","coverage":coverage}))
        }
        ("vectors", "status") if option(args, "--import").is_none() => {
            validate_options(args, 2, &[("--profile", false)])?;
            let profile = CompatibilityProfileId(parse_hex(
                required_option(args, "--profile")?,
                "profile ID",
            )?);
            let host = LocalHost::open(&args[1], None, RelAccess::View)?;
            let coverage = host.instance.vector_status(host.rel, profile)?;
            Ok(json!({"operation":"vectors_status","coverage":coverage}))
        }
        ("freshness", "status") if option(args, "--import").is_none() => {
            validate_options(args, 2, &[("--limit", false)])?;
            let limit = number_option(args, "--limit")?.unwrap_or(32);
            let host = LocalHost::open(&args[1], None, RelAccess::View)?;
            let due = host.instance.freshness_due(host.rel, limit)?;
            let due = due
                .into_iter()
                .map(|row| {
                    json!({
                        "boundary_turn":row.boundary_turn, "memory_id":hex(&row.memory_id.0),
                        "from":format!("{:?}",row.from_state).to_ascii_lowercase(),
                        "to":format!("{:?}",row.to_state).to_ascii_lowercase(),
                    })
                })
                .collect::<Vec<_>>();
            Ok(json!({"operation":"freshness_status","due":due}))
        }
        ("dream", "status") if option(args, "--import").is_some() => {
            validate_options(args, 2, &[("--import", false), ("--phy", false)])?;
            let id = required_option(args, "--import")?;
            let host = LocalHost::open(&args[1], option(args, "--phy"), RelAccess::View)?;
            let progress = host
                .instance
                .native_import_dream_progress(host.rel, id, host.phy)?;
            Ok(json!({"operation":"stage_status","stage":"dream","progress":progress}))
        }
        ("dream" | "entity-resolution", "status") if option(args, "--import").is_none() => {
            validate_options(args, 2, &[("--phy", false)])?;
            let host = LocalHost::open(&args[1], option(args, "--phy"), RelAccess::View)?;
            let stage = if family == "dream" {
                ImportStage::Dream
            } else {
                ImportStage::Entity
            };
            let progress = host.instance.live_stage_status(host.rel, host.phy, stage)?;
            Ok(json!({"operation":"stage_status","stage":family,"progress":progress}))
        }
        (_, "status") => {
            validate_options(args, 2, &[("--import", false)])?;
            let id = option(args, "--import");
            let host = LocalHost::open(&args[1], None, RelAccess::View)?;
            if family != "insomnia" && id.is_none() {
                return Err(invalid("stage status requires --import"));
            }
            let progress = host.instance.processing_status(host.rel, id)?;
            let import = id
                .map(|id| host.instance.native_import_status(host.rel, id))
                .transpose()?
                .flatten();
            Ok(
                json!({"operation":"stage_status","stage":family,"insomnia":progress,"import":import}),
            )
        }
        (_, "run" | "build") => {
            validate_options(args, 2, PROCESS_OPTIONS)?;
            let selection = if option(args, "--import").is_some() {
                None
            } else {
                Some(match family {
                    "insomnia" => LiveProcessingSelection::Insomnia,
                    "entity-resolution" => LiveProcessingSelection::Entity,
                    "dream" => LiveProcessingSelection::Dream,
                    _ => return Err(invalid("stage run requires --import")),
                })
            };
            let target = if selection == Some(LiveProcessingSelection::Insomnia) {
                "idle"
            } else {
                "ready"
            };
            process_from_args(&args[1], args, Some(target), selection)
        }
        _ => Err(invalid("unsupported owner processing operation")),
    }
}

fn process_from_args(
    path: &str,
    args: &[String],
    default_target: Option<&str>,
    selection: Option<LiveProcessingSelection>,
) -> Result<Value, ProductError> {
    let target = option(args, "--until").or(default_target).unwrap_or("");
    if !matches!(target, "idle" | "ready" | "entity-resolution") {
        return Err(invalid("--until must be idle, ready, or entity-resolution"));
    }
    let import_id = option(args, "--import");
    if target == "entity-resolution" && import_id.is_none() {
        return Err(invalid("--until entity-resolution requires --import"));
    }
    let episode = option(args, "--episode")
        .map(|value| parse_hex(value, "Episode ID").map(reliquary_memory::EpisodeId))
        .transpose()?;
    let unattended = args.iter().any(|arg| arg == "--wait");
    let saved_only = args.iter().any(|arg| arg == "--saved-only");
    if saved_only && (import_id.is_none() || episode.is_none() || option(args, "--until").is_some())
    {
        return Err(invalid(
            "--saved-only requires --import and --episode, without a later-stage target",
        ));
    }
    if unattended && (import_id.is_none() || episode.is_some() || selection.is_some()) {
        return Err(invalid(
            "--wait requires a native import without a named Episode or live stage",
        ));
    }
    let max_episodes = number_option(args, "--max-episodes")?.unwrap_or(128);
    if !(1..=reliquary_memory::MAX_PROCESS_EPISODES).contains(&max_episodes) {
        return Err(invalid("--max-episodes is outside the supported bounds"));
    }
    let mut configured = runtime(config_path(args))?;
    if let Some(system) = option(args, "--manual-system") {
        if !matches!(
            system,
            "insomnia"
                | "dream"
                | "entity_extraction"
                | "entity_resolution"
                | "vectors"
                | "archive"
        ) {
            return Err(invalid("manual system must be a processing stage"));
        }
        configured = configured.for_manual_run(system).map_err(config_error)?;
    }
    let host = LocalHost::open(path, option(args, "--phy"), RelAccess::Operate)?;
    if saved_only {
        let import_id = import_id.ok_or_else(|| invalid("--saved-only requires --import"))?;
        let episode = episode.ok_or_else(|| invalid("--saved-only requires --episode"))?;
        let complete = host.instance.resume_saved_import_episode(
            host.rel,
            &configured,
            import_id,
            host.phy,
            episode,
        )?;
        let insomnia = host.instance.processing_status(host.rel, Some(import_id))?;
        return Ok(
            json!({"operation":"resume_saved_episode","import_id":import_id,"ok":complete,"insomnia":insomnia}),
        );
    }
    run_selected_processing(
        &host,
        &configured,
        import_id,
        max_episodes,
        target,
        selection,
        episode,
        args.iter().any(|arg| arg == "--live-status"),
        unattended,
    )
}

pub(crate) fn run_processing(
    host: &LocalHost,
    configured: &ConfiguredRuntime,
    import_id: Option<&str>,
    max_episodes: usize,
    target: &str,
) -> Result<Value, ProductError> {
    run_selected_processing(
        host,
        configured,
        import_id,
        max_episodes,
        target,
        None,
        None,
        false,
        import_id.is_some(),
    )
}

fn run_selected_processing(
    host: &LocalHost,
    configured: &ConfiguredRuntime,
    import_id: Option<&str>,
    max_episodes: usize,
    target: &str,
    selection: Option<LiveProcessingSelection>,
    retry_episode: Option<reliquary_memory::EpisodeId>,
    live_status: bool,
    unattended: bool,
) -> Result<Value, ProductError> {
    run_selected_processing_with_progress(
        host,
        configured,
        import_id,
        max_episodes,
        target,
        selection,
        retry_episode,
        live_status,
        unattended,
        &mut std::io::stderr(),
    )
}

pub(crate) fn run_selected_processing_with_progress<W: std::io::Write>(
    host: &LocalHost,
    configured: &ConfiguredRuntime,
    import_id: Option<&str>,
    max_episodes: usize,
    target: &str,
    selection: Option<LiveProcessingSelection>,
    retry_episode: Option<reliquary_memory::EpisodeId>,
    live_status: bool,
    unattended: bool,
    progress_output: &mut W,
) -> Result<Value, ProductError> {
    use std::time::{Duration, Instant};
    let interrupt = crate::interruption::InterruptGuard::install()?;
    let options = ProcessOptions {
        import_id: import_id.map(str::to_owned),
        destination: host.phy,
        max_episodes,
    };
    let job = match (selection, retry_episode) {
        (None, None) if unattended => host.instance.start_import_processing_unattended(
            host.rel,
            configured,
            options,
            target == "entity-resolution",
        )?,
        (None, episode) if target == "entity-resolution" => host
            .instance
            .start_import_entity_resolution(host.rel, configured, options, episode)?,
        (Some(selection), None) => host.instance.start_live_processing_stage(
            host.rel,
            configured,
            host.phy,
            max_episodes,
            selection,
        )?,
        (None, Some(episode)) => host
            .instance
            .resume_held_processing(host.rel, configured, options, episode)?,
        (None, None) => host
            .instance
            .start_processing(host.rel, configured, options)?,
        (Some(_), Some(_)) => {
            return Err(invalid(
                "held Episode retry requires the work resume command",
            ));
        }
    };
    let mut last_stages = None;
    let mut emit_live_status = |event, output: &mut W| -> Result<(), ProductError> {
        if live_status {
            let status = job.live_status()?;
            let destination_status = job.live_destination_status()?;
            let stages = (
                status
                    .items
                    .iter()
                    .map(|item| item.stage)
                    .collect::<Vec<_>>(),
                destination_status.as_ref().map(|status| {
                    status
                        .items
                        .iter()
                        .map(|item| item.stage)
                        .collect::<Vec<_>>()
                }),
            );
            let event = if event == "heartbeat"
                && last_stages.as_ref().is_some_and(|last| *last != stages)
            {
                "stage_transition"
            } else {
                event
            };
            last_stages = Some(stages);
            write_progress_line(
                output,
                &json!({
                    "operation":"live_status", "event":event, "status":status,
                    "destination_status":destination_status,
                }),
            )?;
        }
        Ok(())
    };
    emit_live_status("start", progress_output)?;
    let mut last_report = None;
    let mut next_report = Instant::now();
    while !job.is_finished() {
        if interrupt.interrupted() {
            job.request_stop();
        }
        if Instant::now() >= next_report {
            emit_live_status("heartbeat", progress_output)?;
            let progress = json!({"operation":"processing_progress","report":job.poll()?});
            if live_status || last_report.as_ref() != Some(&progress) {
                write_progress_line(progress_output, &progress)?;
                last_report = Some(progress);
            }
            next_report = Instant::now() + Duration::from_secs(1);
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    if live_status {
        write_progress_line(
            progress_output,
            &json!({"operation":"processing_progress","event":"terminal","report":job.poll()?}),
        )?;
    }
    emit_live_status("terminal", progress_output)?;
    let report = job.join()?;
    let entity_complete = target == "entity-resolution"
        && report.state == ProcessingState::Incomplete
        && report
            .stages
            .iter()
            .any(|stage| stage.stage == ImportStage::Entity && stage.state == StageState::Complete);
    let ok = report.state == ProcessingState::Ready
        || entity_complete
        || target == "idle" && report.state == ProcessingState::Idle;
    Ok(json!({"operation":"process","until":target,"ok":ok,"report":report}))
}

/// Write one complete JSON record and immediately flush redirected stderr.
fn write_progress_line(out: &mut impl std::io::Write, value: &Value) -> Result<(), ProductError> {
    let line = format!("{value}\n");
    out.write_all(line.as_bytes())
        .and_then(|_| out.flush())
        .map_err(|error| {
            ProductError::new(
                ProductErrorKind::Io,
                format!("could not write processing progress: {}", error.kind()),
            )
        })
}
