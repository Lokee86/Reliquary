//! Standalone owner-scoped managed stages. Reuse the native host workers and
//! their durable publication/checkpoint paths rather than importing worker policy.
use super::*;
use crate::local_host::{LocalHost, RelAccess};
use reliquary_memory::{
    LiveState, LiveStatusSnapshot, LiveWaitReason, LiveWorkflow, ManagedAuditStatus, OwnerKind,
};
use std::time::{Duration, Instant};

pub(crate) fn run(family: &str, args: &[String]) -> Result<Value, ProductError> {
    run_with_progress(family, args, &mut std::io::stderr())
}

pub(crate) fn run_with_progress(
    family: &str,
    args: &[String],
    progress_output: &mut impl std::io::Write,
) -> Result<Value, ProductError> {
    let perception = family != "ego";
    let ego = family != "perception";
    match args.first().map(String::as_str) {
        Some("status") => {
            validate_options(args, 2, &[("--phy", false)])?;
            let phy_path = required_option(args, "--phy")?;
            let host = LocalHost::open(&args[1], Some(phy_path), RelAccess::View)?;
            let status = host
                .instance
                .managed_audit_status(host.rel, host.phy.expect("required PHY"))?;
            Ok(json!({"operation":"managed_status","stage":family,"durable":status}))
        }
        Some("run") => {
            validate_options(
                args,
                2,
                &[
                    ("--phy", false),
                    ("--config", false),
                    ("--profile-dir", false),
                    ("--wait-seconds", false),
                    ("--retry-held-ego", false),
                    ("--import-drain", false),
                    ("--live-status", false),
                ],
            )?;
            let phy_path = required_option(args, "--phy")?;
            let wait_seconds = number_option::<u64>(args, "--wait-seconds")?.unwrap_or(300);
            if !(1..=86400).contains(&wait_seconds) {
                return Err(invalid("--wait-seconds must be between 1 and 86400"));
            }
            let retry_held_ego = args.iter().any(|arg| arg == "--retry-held-ego");
            let import_drain = args.iter().any(|arg| arg == "--import-drain");
            let live_status = args.iter().any(|arg| arg == "--live-status");
            if import_drain && !ego {
                return Err(invalid("--import-drain is only used for Ego"));
            }
            if retry_held_ego && !ego {
                return Err(invalid("--retry-held-ego is only used for Ego"));
            }
            let profile = if ego {
                let path = Path::new(required_option(args, "--profile-dir")?);
                if !path.is_dir() {
                    return Err(invalid(
                        "--profile-dir must be an existing protected profile directory",
                    ));
                }
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    if fs::metadata(path)?.permissions().mode() & 0o077 != 0 {
                        return Err(invalid(
                            "--profile-dir must not grant group or public access",
                        ));
                    }
                }
                Some(path)
            } else {
                if option(args, "--profile-dir").is_some() {
                    return Err(invalid("--profile-dir is only used for Ego"));
                }
                None
            };
            let configured = operational::runtime(operational::config_path(args))?;
            let host = LocalHost::open(
                &args[1],
                Some(phy_path),
                if perception {
                    RelAccess::Managed
                } else {
                    RelAccess::Operate
                },
            )?;
            let phy = host.phy.expect("required PHY");
            let [rel_perception, phy_perception, rel_ego, phy_ego] = host
                .instance
                .managed_stage_availability(host.rel, phy, &configured, perception, ego)?;
            // Do not start a subset silently when an explicitly requested stage cannot run.
            if [rel_perception, phy_perception, rel_ego, phy_ego]
                .iter()
                .any(|value| matches!(*value, "disabled" | "blocked_configuration"))
            {
                let pending = |value: &'static str| {
                    if value == "available" {
                        "pending"
                    } else {
                        value
                    }
                };
                let receipt = json!({"operation":"managed_run", "stage":family, "ok":false, "status":"blocked", "stages":{
                    "rel_perception":pending(rel_perception), "phy_perception":pending(phy_perception),
                    "rel_ego":pending(rel_ego), "phy_ego":pending(phy_ego)
                }, "durable":host.instance.managed_audit_status(host.rel, phy)?});
                if live_status {
                    emit_managed_progress(
                        progress_output,
                        &json!({
                            "operation":"managed_progress", "event":"terminal",
                            "stage":family, "status":"blocked", "receipt":receipt,
                        }),
                    )?;
                }
                return Ok(receipt);
            }
            let retried_ego_verifications = if retry_held_ego {
                host.instance.retry_held_rel_ego_verification(
                    phy,
                    host.rel,
                    profile.expect("required Ego profile"),
                    &configured,
                )?
            } else {
                0
            };
            let before = host.instance.managed_audit_status(host.rel, phy)?;
            let interrupt = interruption::InterruptGuard::install()?;
            // Route binding and activation use only this dedicated local Gateway.
            // The same configured dispatcher is shared by both native workers.
            if perception {
                host.gateway
                    .set_perception_only_runtime(Some(&configured))?;
            }
            let mut phy_worker = perception
                .then(|| host.instance.start_phy_perception(phy))
                .transpose()?;
            let mut ego_worker = profile
                .map(|profile| {
                    // A UTF-8 byte upper bound is conservative without a provider-specific tokenizer.
                    if import_drain {
                        host.instance.start_ego_import_worker(
                            phy,
                            &[host.rel],
                            profile,
                            &configured,
                            |text| text.len() as u64,
                        )
                    } else {
                        host.instance.start_ego_worker(
                            phy,
                            &[host.rel],
                            profile,
                            &configured,
                            |text| text.len() as u64,
                        )
                    }
                })
                .transpose()?;

            let start = Instant::now();
            let mut idle_since = None;
            let mut next_heartbeat = start;
            let mut previous_stages = None;
            let (outcome, rel_status, phy_status) = loop {
                let rel_status = host.instance.live_status(host.rel, OwnerKind::Rel)?;
                let phy_status = host.instance.live_status(phy, OwnerKind::Phylactery)?;
                if live_status {
                    let stages = |status: &LiveStatusSnapshot| {
                        status
                            .items
                            .iter()
                            .map(|item| (item.workflow, item.stage, item.state))
                            .collect::<Vec<_>>()
                    };
                    let current = (stages(&rel_status), stages(&phy_status));
                    let event = match previous_stages.as_ref() {
                        None => Some("start"),
                        Some(previous) if *previous != current => Some("stage_transition"),
                        Some(_) if Instant::now() >= next_heartbeat => Some("heartbeat"),
                        Some(_) => None,
                    };
                    if let Some(event) = event {
                        emit_managed_progress(
                            progress_output,
                            &json!({
                                "operation":"managed_progress", "event":event,
                                "stage":family, "rel":rel_status, "phy":phy_status,
                            }),
                        )?;
                        next_heartbeat = Instant::now() + Duration::from_secs(1);
                    }
                    previous_stages = Some(current);
                }
                let durable = host.instance.managed_audit_status(host.rel, phy)?;
                let idle = scheduled_idle(&durable, &rel_status, &phy_status, perception, ego)
                    && (!import_drain || (durable.rel_ego_current && durable.phy_ego_current));
                // The held REL must not block the other requested work. Stop
                // once that independent work reaches its ordinary idle cut.
                if ego
                    && durable.phy_ego_revision.is_some()
                    && verification_held(&rel_status)
                    && scheduled_idle(&durable, &rel_status, &phy_status, perception, false)
                    && if import_drain {
                        durable.phy_ego_current
                            && workflow_idle(
                                &phy_status,
                                LiveWorkflow::Ego,
                                perception && durable.phy_ego_shared_idle,
                            )
                    } else {
                        phy_ego_idle(&phy_status, perception && durable.phy_ego_shared_idle)
                    }
                {
                    break ("held", rel_status, phy_status);
                }
                if idle {
                    let since = idle_since.get_or_insert_with(Instant::now);
                    if since.elapsed() >= Duration::from_secs(1) {
                        break ("quiescent", rel_status, phy_status);
                    }
                } else {
                    idle_since = None;
                }
                if interrupt.interrupted() {
                    break ("interrupted", rel_status, phy_status);
                }
                if start.elapsed() >= Duration::from_secs(wait_seconds) {
                    break ("wait_elapsed", rel_status, phy_status);
                }
                std::thread::sleep(Duration::from_millis(250));
            };
            // Disable new REL work, then drain the existing workers. The owning
            // Gateway joins its REL worker at drop; durable checkpoints remain.
            if perception {
                host.gateway.set_perception_only_runtime(None)?;
            }
            if let Some(worker) = phy_worker.as_mut() {
                worker.stop().map_err(|_| {
                    ProductError::new(
                        ProductErrorKind::Unavailable,
                        "PHY Perception worker did not drain",
                    )
                })?;
            }
            if let Some(worker) = ego_worker.as_mut() {
                worker.stop().map_err(|_| {
                    ProductError::new(ProductErrorKind::Unavailable, "Ego worker did not drain")
                })?;
            }
            let durable = host.instance.managed_audit_status(host.rel, phy)?;
            if live_status {
                emit_managed_progress(
                    progress_output,
                    &json!({
                        "operation":"managed_progress", "event":"terminal",
                        "stage":family, "status":outcome, "rel":rel_status, "phy":phy_status,
                        "durable":durable,
                    }),
                )?;
            }
            Ok(json!({
                "operation":"managed_run", "stage":family,
                "ok":outcome == "quiescent",
                "status":outcome, "durable":durable,
                "retried_ego_verifications": retried_ego_verifications,
                "import_drain": import_drain,
                "stages": {
                    "rel_perception": stage_outcome(perception, &rel_status, LiveWorkflow::Perception, durable.rel_perception.bootstrap_complete && !durable.rel_perception.active_work, perception_changed(before.rel_perception, durable.rel_perception), outcome),
                    "phy_perception": stage_outcome(perception, &phy_status, LiveWorkflow::Perception, durable.phy_perception.bootstrap_complete && !durable.phy_perception.active_work, perception_changed(before.phy_perception, durable.phy_perception), outcome),
                    "rel_ego": stage_outcome(ego, &rel_status, LiveWorkflow::Ego, durable.rel_ego_revision.is_some(), durable.rel_ego_revision != before.rel_ego_revision, outcome),
                    "phy_ego": stage_outcome(ego, &phy_status, LiveWorkflow::Ego, durable.phy_ego_revision.is_some(), durable.phy_ego_revision != before.phy_ego_revision, outcome),
                },
                "last_live":{"rel":rel_status, "phy":phy_status},
            }))
        }
        _ => Err(invalid("managed stage requires status or run")),
    }
}

/// The same content-free status snapshots that drive selected-worker quiescence.
/// Flush each record even when stderr is redirected to a buffered file.
fn emit_managed_progress(out: &mut impl std::io::Write, value: &Value) -> Result<(), ProductError> {
    out.write_all(format!("{value}\n").as_bytes())
        .and_then(|_| out.flush())
        .map_err(|error| {
            ProductError::new(
                ProductErrorKind::Io,
                format!("could not write managed progress: {}", error.kind()),
            )
        })
}

fn verification_held(snapshot: &LiveStatusSnapshot) -> bool {
    snapshot.items.iter().any(|item| {
        item.workflow == LiveWorkflow::Ego
            && item.stage == Some(reliquary_memory::LiveStage::Verification)
            && item.state == LiveState::Held
    })
}

/// Idle must actually have been observed for every selected workflow. A
/// recent successful sub-stage or an empty snapshot never proves quiescence.
fn workflow_idle(
    snapshot: &LiveStatusSnapshot,
    workflow: LiveWorkflow,
    shared_ego_wait: bool,
) -> bool {
    !snapshot.truncated
        && snapshot.items.iter().any(|item| {
            item.workflow == workflow
                && (item.state == LiveState::Idle
                    || (shared_ego_wait
                        && item.state == LiveState::Waiting
                        && item.waiting_on == Some(LiveWaitReason::Audit)))
        })
        && snapshot
            .items
            .iter()
            .filter(|item| item.workflow == workflow)
            .all(|item| {
                matches!(item.state, LiveState::Idle | LiveState::Complete)
                    || (shared_ego_wait
                        && item.state == LiveState::Waiting
                        && item.waiting_on == Some(LiveWaitReason::Audit))
            })
}

/// A routine cadence hold is not an exhausted verification or provider pause.
fn phy_ego_idle(snapshot: &LiveStatusSnapshot, shared: bool) -> bool {
    workflow_idle(snapshot, LiveWorkflow::Ego, shared)
        || (!snapshot.truncated
            && snapshot
                .items
                .iter()
                .any(|item| item.workflow == LiveWorkflow::Ego && cadence_hold(item))
            && snapshot
                .items
                .iter()
                .filter(|item| item.workflow == LiveWorkflow::Ego)
                .all(|item| {
                    matches!(item.state, LiveState::Idle | LiveState::Complete)
                        || cadence_hold(item)
                }))
}

fn cadence_hold(item: &reliquary_memory::LiveStatusItem) -> bool {
    item.state == LiveState::Held
        && item
            .diagnostic
            .as_ref()
            .is_some_and(|detail| detail.code() == reliquary_memory::DiagnosticCode::AuditCadence)
}

fn perception_changed(
    before: reliquary_memory::PerceptionProgressStatus,
    after: reliquary_memory::PerceptionProgressStatus,
) -> bool {
    before.bootstrap_complete != after.bootstrap_complete
        || before.observation_version != after.observation_version
        || before.settlement_version != after.settlement_version
        || before.checkpoint_fingerprint != after.checkpoint_fingerprint
}

fn stage_outcome(
    selected: bool,
    snapshot: &LiveStatusSnapshot,
    workflow: LiveWorkflow,
    durable: bool,
    changed: bool,
    outcome: &str,
) -> &'static str {
    if !selected {
        return "not_requested";
    }
    let items: Vec<_> = snapshot
        .items
        .iter()
        .filter(|item| item.workflow == workflow)
        .collect();
    if items
        .iter()
        .any(|item| item.state == LiveState::Held && !cadence_hold(item))
    {
        return "held";
    }
    if items.iter().any(|item| item.state == LiveState::Retrying) {
        return "retrying";
    }
    if durable
        && (workflow_idle(snapshot, workflow, true)
            || (workflow == LiveWorkflow::Ego && phy_ego_idle(snapshot, true)))
    {
        if changed {
            "complete"
        } else {
            "no_eligible_work"
        }
    } else if outcome == "interrupted" {
        "interrupted"
    } else {
        "pending"
    }
}

fn scheduled_idle(
    status: &ManagedAuditStatus,
    rel: &LiveStatusSnapshot,
    phy: &LiveStatusSnapshot,
    perception: bool,
    ego: bool,
) -> bool {
    (!perception
        || (status.rel_perception.bootstrap_complete
            && !status.rel_perception.active_work
            && status.phy_perception.bootstrap_complete
            && !status.phy_perception.active_work
            && workflow_idle(rel, LiveWorkflow::Perception, false)
            && workflow_idle(phy, LiveWorkflow::Perception, false)
            && workflow_idle(rel, LiveWorkflow::Audit, false)
            && workflow_idle(phy, LiveWorkflow::Audit, false)))
        && (!ego
            || (status.rel_ego_revision.is_some()
                && status.phy_ego_revision.is_some()
                && workflow_idle(rel, LiveWorkflow::Ego, false)
                && phy_ego_idle(phy, perception && status.phy_ego_shared_idle)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use reliquary_memory::{LiveStatusItem, PerceptionProgressStatus};

    fn item(
        workflow: LiveWorkflow,
        state: LiveState,
        waiting_on: Option<LiveWaitReason>,
    ) -> LiveStatusItem {
        LiveStatusItem {
            workflow,
            state,
            stage: None,
            operation_ref: None,
            attempt: None,
            route: None,
            waiting_on,
            queued_for_ms: None,
            stage_elapsed_ms: None,
            last_progress_at_ms: None,
            counts: None,
            native_dream: None,
            work_unit: None,
            diagnostic: None,
            retry_in_ms: None,
        }
    }

    fn snapshot(items: Vec<LiveStatusItem>) -> LiveStatusSnapshot {
        LiveStatusSnapshot {
            schema_version: 1,
            observed_at_ms: 0,
            owner_kind: "fixture",
            owner_id: String::new(),
            workflows: items.iter().map(|item| item.workflow).collect(),
            items,
            truncated: false,
        }
    }

    #[test]
    fn held_verification_is_not_scheduled_idle() {
        let settled = PerceptionProgressStatus {
            bootstrap_complete: true,
            active_work: false,
            observation_version: 1,
            settlement_version: 1,
            checkpoint_fingerprint: Some([1; 32]),
        };
        let durable = ManagedAuditStatus {
            rel_perception: settled,
            phy_perception: settled,
            rel_ego_revision: Some(1),
            phy_ego_revision: Some(1),
            rel_ego_current: false,
            phy_ego_current: true,
            phy_ego_shared_idle: true,
        };
        assert!(perception_changed(
            settled,
            PerceptionProgressStatus {
                settlement_version: 2,
                ..settled
            }
        ));
        assert!(!perception_changed(settled, settled));
        assert!(perception_changed(
            settled,
            PerceptionProgressStatus {
                checkpoint_fingerprint: Some([2; 32]),
                ..settled
            }
        ));
        let mut held = item(LiveWorkflow::Ego, LiveState::Held, None);
        held.stage = Some(reliquary_memory::LiveStage::Verification);
        held.attempt = Some(4);
        let rel = snapshot(vec![held]);
        let phy = snapshot(vec![item(LiveWorkflow::Ego, LiveState::Idle, None)]);
        assert!(verification_held(&rel));
        assert!(!scheduled_idle(&durable, &rel, &phy, false, true));
        assert!(workflow_idle(&phy, LiveWorkflow::Ego, false));
        let mut cadence = item(LiveWorkflow::Ego, LiveState::Held, None);
        cadence.stage = Some(reliquary_memory::LiveStage::Audit);
        cadence.diagnostic = Some(reliquary_memory::DiagnosticDetail::new(
            reliquary_memory::DiagnosticCode::AuditCadence,
        ));
        assert!(phy_ego_idle(&snapshot(vec![cadence]), false));
        assert!(!phy_ego_idle(
            &snapshot(vec![item(LiveWorkflow::Ego, LiveState::Retrying, None)]),
            false
        ));

        let args = [
            "run",
            "fixture.rel",
            "--retry-held-ego",
            "--phy",
            "fixture.phy",
        ]
        .map(str::to_owned);
        assert!(
            validate_options(&args, 2, &[("--retry-held-ego", false), ("--phy", false)]).is_ok()
        );
    }

    #[test]
    fn quiescence_distinguishes_shared_cadence_from_a_retry() {
        let settled = PerceptionProgressStatus {
            bootstrap_complete: true,
            active_work: false,
            observation_version: 1,
            settlement_version: 1,
            checkpoint_fingerprint: Some([1; 32]),
        };
        let mut durable = ManagedAuditStatus {
            rel_perception: settled,
            phy_perception: settled,
            rel_ego_revision: Some(1),
            phy_ego_revision: Some(1),
            rel_ego_current: true,
            phy_ego_current: true,
            phy_ego_shared_idle: true,
        };
        let mut rel = snapshot(vec![
            item(LiveWorkflow::Perception, LiveState::Idle, None),
            item(LiveWorkflow::Audit, LiveState::Idle, None),
            item(LiveWorkflow::Ego, LiveState::Idle, None),
        ]);
        let phy = snapshot(vec![
            item(LiveWorkflow::Perception, LiveState::Idle, None),
            item(LiveWorkflow::Audit, LiveState::Idle, None),
            item(
                LiveWorkflow::Ego,
                LiveState::Waiting,
                Some(LiveWaitReason::Audit),
            ),
        ]);
        assert!(scheduled_idle(&durable, &rel, &phy, true, true));
        durable.phy_ego_current = false;
        assert!(
            scheduled_idle(&durable, &rel, &phy, true, true),
            "below cadence"
        );
        durable.phy_ego_shared_idle = false;
        assert!(
            !scheduled_idle(&durable, &rel, &phy, true, true),
            "audit still required"
        );
        durable.phy_ego_shared_idle = true;
        rel.items[0].state = LiveState::Retrying;
        rel.items[0].retry_in_ms = Some(10_000);
        assert!(
            !scheduled_idle(&durable, &rel, &phy, true, true),
            "review retry must block success"
        );
        rel.items[0].retry_in_ms = None;
        rel.items[0].state = LiveState::Idle;
        assert!(
            scheduled_idle(&durable, &rel, &phy, true, true),
            "retry settled"
        );
        assert!(
            !scheduled_idle(&durable, &rel, &phy, false, true),
            "independent Ego must not treat shared audit wait as idle"
        );
    }
}
