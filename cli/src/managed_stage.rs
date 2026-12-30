//! Standalone owner-scoped managed stages. Reuse the native host workers and
//! their durable publication/checkpoint paths rather than importing worker policy.
use super::*;
use crate::local_host::{LocalHost, RelAccess};
use reliquary_memory::{
    LiveState, LiveStatusSnapshot, LiveWaitReason, LiveWorkflow, ManagedAuditStatus, OwnerKind,
};
use std::time::{Duration, Instant};

pub(crate) fn run(family: &str, args: &[String]) -> Result<Value, ProductError> {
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
                ],
            )?;
            let phy_path = required_option(args, "--phy")?;
            let wait_seconds = number_option::<u64>(args, "--wait-seconds")?.unwrap_or(300);
            if !(1..=86400).contains(&wait_seconds) {
                return Err(invalid("--wait-seconds must be between 1 and 86400"));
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
            host.instance.validate_managed_stage_policy(
                host.rel,
                phy,
                &configured,
                perception,
                ego,
            )?;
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
                    host.instance
                        .start_ego_worker(phy, &[host.rel], profile, &configured, |text| {
                            text.len() as u64
                        })
                })
                .transpose()?;

            let start = Instant::now();
            let mut idle_since = None;
            let (outcome, rel_status, phy_status) = loop {
                let rel_status = host.instance.live_status(host.rel, OwnerKind::Rel)?;
                let phy_status = host.instance.live_status(phy, OwnerKind::Phylactery)?;
                let durable = host.instance.managed_audit_status(host.rel, phy)?;
                let idle = scheduled_idle(&durable, &rel_status, &phy_status, perception, ego);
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
            Ok(json!({
                "operation":"managed_run", "stage":family,
                "ok":outcome == "quiescent",
                "status":outcome, "durable":durable,
                "last_live":{"rel":rel_status, "phy":phy_status},
            }))
        }
        _ => Err(invalid("managed stage requires status or run")),
    }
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
                && workflow_idle(
                    phy,
                    LiveWorkflow::Ego,
                    perception && status.phy_ego_shared_idle,
                )))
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
    fn quiescence_distinguishes_shared_cadence_from_a_retry() {
        let settled = PerceptionProgressStatus {
            bootstrap_complete: true,
            active_work: false,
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
