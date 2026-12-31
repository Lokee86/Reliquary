//! Managed phases invoke the native workers and verify durable owner cuts.
use super::*;
use crate::{
    DiagnosticCode, LiveState, LiveStatusSnapshot, LiveWaitReason, LiveWorkflow, OwnerKind,
};
use std::time::Instant;

pub(super) fn perception_complete(status: &ManagedAuditStatus) -> bool {
    status.rel_perception.bootstrap_complete
        && !status.rel_perception.active_work
        && status.phy_perception.bootstrap_complete
        && !status.phy_perception.active_work
}

fn workflow_idle(snapshot: &LiveStatusSnapshot, workflow: LiveWorkflow, shared: bool) -> bool {
    !snapshot.truncated
        && snapshot.items.iter().any(|item| {
            item.workflow == workflow
                && (item.state == LiveState::Idle
                    || (shared
                        && item.state == LiveState::Waiting
                        && item.waiting_on == Some(LiveWaitReason::Audit)))
        })
        && snapshot
            .items
            .iter()
            .filter(|item| item.workflow == workflow)
            .all(|item| {
                matches!(item.state, LiveState::Idle | LiveState::Complete)
                    || (shared
                        && item.state == LiveState::Waiting
                        && item.waiting_on == Some(LiveWaitReason::Audit))
            })
}

pub(super) fn run(
    gateway: &Gateway,
    instance: &Instance,
    runtime: &ConfiguredRuntime,
    request: &ImportLifecycleRequest,
    profile: &Path,
    phase: ImportLifecyclePhase,
    stop: &AtomicBool,
    deadline: &mut Instant,
    mut observe: impl FnMut(&ManagedAuditStatus),
) -> Result<Attempt, ProductError> {
    let phy = request
        .destination
        .ok_or_else(|| invalid("managed lifecycle requires a PHY"))?;
    let perception = phase == ImportLifecyclePhase::Perception;
    let ego = phase == ImportLifecyclePhase::Ego;
    let availability =
        instance.managed_stage_availability(request.owner, phy, runtime, perception, ego)?;
    if availability
        .iter()
        .any(|value| matches!(*value, "disabled" | "blocked_configuration"))
    {
        return Ok(Attempt::Held("managed_stage_unavailable"));
    }
    let mut phy_worker = None;
    let mut ego_worker = None;
    // The caller must use a dedicated Gateway for managed runs; suspend
    // activation even when starting a subsequent worker fails.
    if perception {
        gateway.set_perception_only_runtime(Some(runtime))?;
        match instance.start_phy_perception(phy) {
            Ok(worker) => phy_worker = Some(worker),
            Err(error) => {
                let cleanup_started = Instant::now();
                let cleanup = gateway.set_perception_only_runtime(None);
                *deadline += cleanup_started.elapsed();
                cleanup?;
                return Err(error);
            }
        }
    }
    if ego {
        ego_worker = Some(instance.start_ego_import_worker(
            phy,
            &[request.owner],
            profile,
            runtime,
            |text| text.len() as u64,
        )?);
    }
    let result = (|| -> Result<Attempt, ProductError> {
        let mut idle_since = None;
        loop {
            if stop.load(Ordering::Acquire) {
                return Ok(Attempt::Paused);
            }
            let durable = instance.managed_audit_status(request.owner, phy)?;
            observe(&durable);
            let rel = instance.live_status(request.owner, OwnerKind::Rel)?;
            let private = instance.live_status(phy, OwnerKind::Phylactery)?;
            let relevant = |item: &crate::LiveStatusItem| {
                if perception {
                    matches!(
                        item.workflow,
                        LiveWorkflow::Perception | LiveWorkflow::Audit
                    )
                } else {
                    item.workflow == LiveWorkflow::Ego
                }
            };
            let mut retry = None;
            let mut isolated = [None, None];
            for (index, snapshot) in [&rel, &private].into_iter().enumerate() {
                for item in snapshot.items.iter().filter(|item| relevant(item)) {
                    if let Some(detail) = item.diagnostic {
                        if matches!(item.state, LiveState::Held | LiveState::Failed)
                            && detail.code() != DiagnosticCode::AuditCadence
                        {
                            if detail.blocks_provider() {
                                return Ok(Attempt::Held(detail.code().as_str()));
                            }
                            if item.state == LiveState::Held || !detail.is_processing_retry() {
                                isolated[index] = Some(detail.code().as_str());
                            }
                        }
                        if matches!(item.state, LiveState::Retrying | LiveState::Failed)
                            && detail.is_processing_retry()
                        {
                            let delay = item
                                .retry_in_ms
                                .map(Duration::from_millis)
                                .unwrap_or_default()
                                .max(detail.retry_delay().unwrap_or_default());
                            if retry.is_none_or(|(_, previous)| delay > previous) {
                                retry = Some((detail, delay));
                            }
                        }
                    } else if matches!(item.state, LiveState::Held | LiveState::Failed) {
                        isolated[index] = Some("managed_stage_held");
                    }
                }
            }
            if isolated.iter().any(Option::is_some) {
                let ordinary_idle = |snapshot: &LiveStatusSnapshot, shared| {
                    if perception {
                        workflow_idle(snapshot, LiveWorkflow::Perception, false)
                            && workflow_idle(snapshot, LiveWorkflow::Audit, false)
                    } else {
                        workflow_idle(snapshot, LiveWorkflow::Ego, shared)
                    }
                };
                if (isolated[0].is_some() || ordinary_idle(&rel, false))
                    && (isolated[1].is_some()
                        || ordinary_idle(&private, durable.phy_ego_shared_idle))
                {
                    return Ok(Attempt::Held(
                        isolated.into_iter().flatten().next().expect("checked hold"),
                    ));
                }
            }
            if let Some((detail, delay)) = retry {
                return Ok(Attempt::Retry {
                    stage: phase_key(phase).into(),
                    detail,
                    delay,
                });
            }
            let idle = if perception {
                perception_complete(&durable)
                    && workflow_idle(&rel, LiveWorkflow::Perception, false)
                    && workflow_idle(&private, LiveWorkflow::Perception, false)
                    && workflow_idle(&rel, LiveWorkflow::Audit, false)
                    && workflow_idle(&private, LiveWorkflow::Audit, false)
            } else {
                durable.rel_ego_current
                    && durable.phy_ego_current
                    && workflow_idle(&rel, LiveWorkflow::Ego, false)
                    && workflow_idle(&private, LiveWorkflow::Ego, durable.phy_ego_shared_idle)
            };
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Ok(Attempt::WaitElapsed);
            }
            if idle {
                // Two or more polling observations, with a dwell that fits
                // the documented one-second minimum invocation budget.
                if idle_since.get_or_insert_with(Instant::now).elapsed()
                    >= Duration::from_millis(500)
                {
                    return Ok(Attempt::Complete);
                }
            } else {
                idle_since = None;
            }
            std::thread::sleep(Duration::from_millis(250).min(left));
        }
    })();
    // Required cleanup must drain already-admitted work, but is excluded
    // from the invocation's shared managed wait allowance. Retry deadlines
    // in the durable journal remain absolute and continue aging meanwhile.
    let cleanup_started = Instant::now();
    let cleanup = (|| {
        if perception {
            gateway.set_perception_only_runtime(None)?;
        }
        if let Some(worker) = phy_worker.as_mut() {
            worker
                .stop()
                .map_err(|_| invalid("PHY Perception worker did not drain"))?;
        }
        if let Some(worker) = ego_worker.as_mut() {
            worker
                .stop()
                .map_err(|_| invalid("Ego worker did not drain"))?;
        }
        Ok::<(), ProductError>(())
    })();
    *deadline += cleanup_started.elapsed();
    cleanup?;
    result
}
