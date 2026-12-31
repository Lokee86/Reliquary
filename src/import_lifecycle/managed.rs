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
    selected: [bool; 2],
    foreground_import: Option<&str>,
    stop: &AtomicBool,
    deadline: &mut Instant,
    mut observe: impl FnMut(&ManagedAuditStatus),
) -> Result<Attempt, ProductError> {
    if !selected.iter().any(|value| *value) {
        return Ok(Attempt::ManagedRound(std::array::from_fn(|_| {
            ManagedOwnerOutcome::default()
        })));
    }
    let phy = request
        .destination
        .ok_or_else(|| invalid("managed lifecycle requires a PHY"))?;
    let perception = phase == ImportLifecyclePhase::Perception;
    let ego = phase == ImportLifecyclePhase::Ego;
    let availability =
        instance.managed_stage_availability(request.owner, phy, runtime, perception, ego)?;
    let mut outcomes = std::array::from_fn(|_| ManagedOwnerOutcome::default());
    let mut selected = selected;
    for index in 0..2 {
        if selected[index] {
            let state = availability[if perception { index } else { index + 2 }];
            match state {
                "disabled" => {
                    outcomes[index] = ManagedOwnerOutcome::held("managed_stage_disabled");
                    selected[index] = false;
                }
                "blocked_configuration" => return Ok(Attempt::Held("managed_stage_unavailable")),
                _ => {}
            }
        }
    }
    if !selected.iter().any(|value| *value) {
        return Ok(Attempt::ManagedRound(outcomes));
    }
    let mut phy_worker = None;
    let mut ego_worker = None;
    // The caller must use a dedicated Gateway for managed runs; suspend
    // activation even when starting a subsequent worker fails.
    if perception {
        gateway.set_foreground_import_perception_runtime(
            instance,
            request.owner,
            phy,
            foreground_import,
            selected[0],
            Some(runtime),
        )?;
        if selected[1] {
            match instance.start_phy_perception(phy) {
                Ok(worker) => phy_worker = Some(worker),
                Err(error) => {
                    let cleanup_started = Instant::now();
                    let cleanup = gateway.set_foreground_import_perception_runtime(
                        instance,
                        request.owner,
                        phy,
                        foreground_import,
                        selected[0],
                        None,
                    );
                    *deadline += cleanup_started.elapsed();
                    cleanup?;
                    return Err(error);
                }
            }
        }
    }
    if ego {
        ego_worker = Some(instance.start_ego_selected_import_worker(
            phy,
            request.owner,
            foreground_import,
            selected[0],
            selected[1],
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
            let mut retrying = [false; 2];
            let mut isolated = [None, None];
            for (index, snapshot) in [&rel, &private].into_iter().enumerate() {
                if !selected[index] {
                    continue;
                }
                for item in snapshot.items.iter().filter(|item| relevant(item)) {
                    if let Some(detail) = item.diagnostic {
                        if matches!(
                            item.state,
                            LiveState::Held | LiveState::Failed | LiveState::Retrying
                        ) && detail.code() != DiagnosticCode::AuditCadence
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
                            retrying[index] = true;
                            let delay = item
                                .retry_in_ms
                                .map(Duration::from_millis)
                                .unwrap_or_default()
                                .max(detail.retry_delay().unwrap_or_default());
                            if retry
                                .as_ref()
                                .is_none_or(|(_, _, previous)| delay > *previous)
                            {
                                retry = Some((index, detail, delay));
                            }
                        }
                    } else if matches!(item.state, LiveState::Held | LiveState::Failed) {
                        isolated[index] = Some("managed_stage_held");
                    }
                }
            }
            let owner_idle = |index: usize| {
                let snapshot = [&rel, &private][index];
                if perception {
                    let status = [durable.rel_perception, durable.phy_perception][index];
                    status.bootstrap_complete
                        && !status.active_work
                        && workflow_idle(snapshot, LiveWorkflow::Perception, false)
                        && workflow_idle(snapshot, LiveWorkflow::Audit, false)
                } else {
                    let current = [durable.rel_ego_current, durable.phy_ego_current][index];
                    current
                        && workflow_idle(
                            snapshot,
                            LiveWorkflow::Ego,
                            index == 1 && durable.phy_ego_shared_idle,
                        )
                }
            };
            let settled = (0..2)
                .all(|index| !selected[index] || isolated[index].is_some() || owner_idle(index));
            if settled && isolated.iter().any(Option::is_some) {
                for index in 0..2 {
                    if selected[index] {
                        outcomes[index] = isolated[index]
                            .map_or_else(ManagedOwnerOutcome::complete, ManagedOwnerOutcome::held);
                    }
                }
                return Ok(Attempt::ManagedRound(outcomes.clone()));
            }
            if let Some((index, detail, delay)) = retry {
                // A retrying owner cannot interrupt an unrelated active owner.
                // Let the independent owner reach idle/held before persisting
                // this attempt and unwinding the invocation.
                let sibling = 1 - index;
                if !selected[sibling]
                    || isolated[sibling].is_some()
                    || owner_idle(sibling)
                    || retrying[sibling]
                {
                    if selected[sibling] && owner_idle(sibling) {
                        outcomes[sibling] = ManagedOwnerOutcome::complete();
                    }
                    if selected[sibling] && isolated[sibling].is_some() {
                        outcomes[sibling] = ManagedOwnerOutcome::held(isolated[sibling].unwrap());
                    }
                    return Ok(Attempt::ManagedRetry {
                        owner: index,
                        outcomes: outcomes.clone(),
                        detail,
                        delay,
                    });
                }
            }
            let idle = settled;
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
                    for index in 0..2 {
                        if selected[index] {
                            outcomes[index] = ManagedOwnerOutcome::complete();
                        }
                    }
                    return Ok(Attempt::ManagedRound(outcomes.clone()));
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
            gateway.set_foreground_import_perception_runtime(
                instance,
                request.owner,
                phy,
                foreground_import,
                selected[0],
                None,
            )?;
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
