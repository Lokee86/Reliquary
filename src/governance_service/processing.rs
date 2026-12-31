//! Launch only an accepted, exact copied import under service-held owner leases.

use super::*;
use crate::{
    ImportLifecycle, ImportLifecycleDisposition, ImportLifecyclePlan, ImportLifecycleRequest,
    ImportLifecycleStatus, OwnerProcessingJob, ProcessOptions, ProcessingState,
};
use reliquary_runtime_gateway::{GatewayError, ProcessingPublicationFence};
use std::collections::BTreeMap;
use std::sync::Arc;

mod controls;
#[cfg(test)]
mod tests;

#[derive(Default)]
pub(super) struct ProcessingJobs(Mutex<BTreeMap<OwnerId, RunningImport>>);

struct RunningImport {
    import_id: String,
    job: RunningJob,
}

enum RunningJob {
    Native(OwnerProcessingJob),
    Lifecycle(LifecycleJob),
}
struct JobCompletion {
    state: ProcessingState,
}
struct LifecycleJob {
    stop: Arc<std::sync::atomic::AtomicBool>,
    worker: Option<std::thread::JoinHandle<Result<ImportLifecycleStatus, ProductError>>>,
    status: Arc<Mutex<Option<ImportLifecycleStatus>>>,
}
impl RunningJob {
    fn is_finished(&self) -> bool {
        match self {
            Self::Native(job) => job.is_finished(),
            Self::Lifecycle(job) => job
                .worker
                .as_ref()
                .is_none_or(|worker| worker.is_finished()),
        }
    }
    fn request_stop(&self) {
        match self {
            Self::Native(job) => job.request_stop(),
            Self::Lifecycle(job) => job.stop.store(true, std::sync::atomic::Ordering::Release),
        }
    }
    fn lifecycle_status(&self) -> Option<ImportLifecycleStatus> {
        match self {
            Self::Native(_) => None,
            Self::Lifecycle(job) => job.status.lock().ok()?.clone(),
        }
    }
    fn join(self) -> Result<JobCompletion, ProductError> {
        Ok(JobCompletion {
            state: match self {
                Self::Native(job) => job.join()?.state,
                Self::Lifecycle(mut job) => {
                    let status = job
                        .worker
                        .take()
                        .ok_or_else(unavailable)?
                        .join()
                        .map_err(|_| unavailable())??;
                    match status.disposition {
                        ImportLifecycleDisposition::Complete
                            if status
                                .background
                                .as_ref()
                                .is_some_and(|tail| !tail.native_import_complete) =>
                        {
                            ProcessingState::ForegroundReady
                        }
                        ImportLifecycleDisposition::Complete => ProcessingState::Ready,
                        ImportLifecycleDisposition::Paused => ProcessingState::Stopped,
                        ImportLifecycleDisposition::Held => ProcessingState::Held,
                        ImportLifecycleDisposition::Failed => ProcessingState::Failed,
                        ImportLifecycleDisposition::Deferred => ProcessingState::Deferred,
                        ImportLifecycleDisposition::Running => ProcessingState::Incomplete,
                    }
                }
            },
        })
    }
}
impl Drop for LifecycleJob {
    fn drop(&mut self) {
        self.stop.store(true, std::sync::atomic::Ordering::Release);
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

impl GovernedService {
    pub(super) fn work_status<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        stop: bool,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        let action = if stop {
            Permission::StopWork
        } else {
            Permission::ViewWork
        };
        let requests = [target.request(action)];
        let jobs = self.processing.0.lock().map_err(|_| unavailable())?;
        self.publish(session, &requests, || {
            let recorded = jobs.get(&target.owner);
            let job = recorded.filter(|active| !active.job.is_finished());
            if stop && let Some(active) = job {
                active.job.request_stop();
            }
            let lifecycle = recorded.and_then(|record| record.job.lifecycle_status());
            let foreground_complete = lifecycle
                .as_ref()
                .is_some_and(|status| status.disposition == ImportLifecycleDisposition::Complete);
            publish(serde_json::json!({
                "import_id": recorded.map(|active| active.import_id.as_str()),
                "running": job.is_some(),
                "foreground_complete":foreground_complete,
                "background_running":foreground_complete && job.is_some(),
                "stop_requested": stop && job.is_some(),
                "lifecycle":lifecycle,
            }))
        })
    }

    pub(super) fn resume_move<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        id: &str,
        conversation: String,
        source: Option<&GovernedSourceIdentity>,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        if session.host_login.is_none() {
            return Err(denied());
        }
        let (profile, default_principal) = self.canonical_capture_identity();
        let (profile, principal) = source
            .map(|s| (s.profile.as_str(), s.principal.as_str()))
            .unwrap_or((&profile, &default_principal));
        let scope = copied_scope(profile, conversation)?;
        let owner = target.owner;
        let mut requests = vec![
            target.request(Permission::AdmitWork),
            target.request(Permission::CreateMemory),
        ];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        self.ensure_mounted(owner)?;
        let reader = self.instance_with_principal(principal, [OwnerGrant::ViewRel(owner)])?;
        let destination = reader
            .inner
            .moved_work_destination(
                owner.into(),
                &scope.namespace(principal),
                &scope.conversation_id(),
                id,
            )?
            .ok_or_else(denied)?
            .map(OwnerId::from);
        let mut grants = vec![OwnerGrant::OperateRel(owner)];
        if let Some(phy) = destination {
            if phy != session.phy() {
                return Err(denied());
            }
            requests.push(phy_request(session, Permission::OperatePhy));
            grants.push(OwnerGrant::OperatePhylactery(phy));
        }
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        let name = format!("move:{id}");
        let mut jobs = self.processing.0.lock().map_err(|_| unavailable())?;
        let mut ready = false;
        if !jobs.get(&owner).is_some_and(|r| !r.job.is_finished()) {
            if let Some(old) = jobs.remove(&owner) {
                ready = old.import_id == name
                    && old
                        .job
                        .join()
                        .is_ok_and(|r| r.state == crate::ProcessingState::Ready);
            }
            if !ready {
                let mut instance = self.instance_with_principal(principal, grants)?;
                Arc::make_mut(&mut instance.inner)
                    .bind_processing_publication(self.scoped_publication_fence(session, &requests));
                let job = instance.start_processing(
                    owner,
                    self.runtime.as_ref().ok_or_else(unavailable)?,
                    ProcessOptions {
                        import_id: None,
                        destination,
                        ..Default::default()
                    },
                )?;
                jobs.insert(
                    owner,
                    RunningImport {
                        import_id: name,
                        job: RunningJob::Native(job),
                    },
                );
            }
        }
        drop(jobs);
        self.publish(session, &requests, || {
            publish(serde_json::json!({"move_id":id,"ready":ready}))
        })
    }

    pub(super) fn resume_capture<T>(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        import_id: &str,
        source: Option<&GovernedSourceIdentity>,
        publish: impl FnOnce(Value) -> T,
    ) -> Result<T, ProductError> {
        if source.is_some() && session.host_login.is_none() {
            return Err(denied());
        }
        let (profile, default_principal) = self.canonical_capture_identity();
        let (profile, principal) = source
            .map(|source| (source.profile.as_str(), source.principal.as_str()))
            .unwrap_or((&profile, &default_principal));
        let (value, requests) = self.start_member_import(
            session,
            target,
            import_id,
            profile,
            principal,
            Permission::AdmitWork,
        )?;
        self.publish(session, &requests, || publish(value))
    }

    pub(super) fn process_accepted_capture(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        import_id: &str,
        profile: &str,
        principal: &str,
    ) {
        if self.runtime.is_some() {
            // Staging already succeeded. The receipt remains the recovery point
            // if a route, destination or worker lease is presently unavailable.
            let _ = self.start_member_import(
                session,
                target,
                import_id,
                profile,
                principal,
                Permission::CaptureTurn,
            );
        }
    }

    fn start_member_import(
        &self,
        session: &GovernedPhySession,
        target: GovernedRelTarget,
        import_id: &str,
        profile: &str,
        principal: &str,
        permission: Permission,
    ) -> Result<(Value, Vec<AccessRequest>), ProductError> {
        self.check_session(session)?;
        let explicit_resume = permission != Permission::CaptureTurn;
        let mut requests = vec![target.request(permission)];
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        self.ensure_mounted(target.owner)?;
        let mut grants = vec![OwnerGrant::ViewRel(target.owner)];
        if self.phy_is_mounted(session.phy()) {
            grants.push(OwnerGrant::ViewPhylactery(session.phy()));
        }
        let reader = self.instance_with_principal(principal, grants)?;
        let accepted = self
            .accepted_import(&reader, target.owner, Some(import_id), profile, principal)?
            .ok_or_else(|| {
                ProductError::invalid("no accepted copied import matches this receipt")
            })?;
        if let Some(destination) = accepted.destination {
            if destination != session.phy() {
                return Err(denied());
            }
            requests.push(phy_request(session, Permission::OperatePhy));
        }
        self.catalog
            .authorize(&session.actor, &requests)
            .map_err(policy_error)?;
        let fence = self.scoped_publication_fence(session, &requests);
        let result = self.launch_import(
            target.owner,
            principal,
            accepted,
            fence,
            false,
            explicit_resume,
        )?;
        Ok((result, requests))
    }

    /// Guard an existing runtime writer using the exact admitted service operation.
    pub(super) fn scoped_publication_fence(
        &self,
        session: &GovernedPhySession,
        requests: &[AccessRequest],
    ) -> ProcessingPublicationFence {
        let catalog = self.catalog.clone();
        let writes = Arc::clone(&self.writes);
        let session = session.clone();
        let publication_requests = requests.to_vec();
        Arc::new(move |publish| {
            let _writes = writes.lock().map_err(|_| GatewayError::RegistryPoisoned)?;
            catalog
                .with_authorized_publication(&session.actor, &publication_requests, |_| {
                    if !session.is_unexpired() {
                        return Err(GatewayError::CredentialRevoked);
                    }
                    publish();
                    Ok(())
                })
                .map_err(|_| GatewayError::CredentialRevoked)?
        })
    }

    /// Reopen only canonical captures whose original destination is still
    /// registered and configured. The current open import is the durable queue.
    pub(super) fn resume_registered_imports(&self) {
        if self.runtime.is_none() {
            return;
        }
        let Ok(recovery) = self.catalog.trusted_recovery_actor() else {
            return;
        };
        let Ok(policy) = self.catalog.snapshot(&recovery) else {
            return;
        };
        if policy.recovery_review_required {
            return;
        }
        let (profile, principal) = self.canonical_capture_identity();
        let phys: Vec<_> = policy
            .members
            .values()
            .filter(|member| !member.revoked)
            .filter_map(|member| {
                member
                    .phy
                    .map(|owner| OwnerId::from_bytes(owner.as_bytes()))
            })
            .filter(|owner| self.phy_is_mounted(*owner))
            .map(OwnerGrant::ViewPhylactery)
            .collect();
        for owner in policy.rels {
            let owner = OwnerId::from_bytes(owner.as_bytes());
            if self.ensure_mounted(owner).is_err() {
                continue;
            }
            let mut grants = vec![OwnerGrant::ViewRel(owner)];
            grants.extend(phys.iter().copied());
            let Ok(reader) = self.instance_with_principal(&principal, grants) else {
                continue;
            };
            let Ok(scope) = copied_scope(&profile, "processing".into()) else {
                continue;
            };
            let namespace = scope.namespace(&principal);
            let Ok(ids) = reader
                .inner
                .accepted_copied_import_ids(owner.into(), &namespace)
            else {
                continue;
            };
            for id in ids {
                let Ok(Some(accepted)) =
                    self.accepted_import(&reader, owner, Some(&id), &profile, &principal)
                else {
                    continue;
                };
                let catalog = self.catalog.clone();
                let writes = Arc::clone(&self.writes);
                let recovery = recovery.clone();
                let destination = accepted
                    .destination
                    .map(|owner| PhyOwnerId::from_bytes(owner.as_bytes()));
                let fence: ProcessingPublicationFence = Arc::new(move |publish| {
                    let _writes = writes.lock().map_err(|_| GatewayError::RegistryPoisoned)?;
                    catalog
                        .with_registered_processing(
                            &recovery,
                            RelOwnerId::from_bytes(owner.as_bytes()),
                            destination,
                            publish,
                        )
                        .map_err(|_| GatewayError::CredentialRevoked)
                });
                if let Ok(result) =
                    self.launch_import(owner, &principal, accepted, fence, true, false)
                    && result["state"] == "running"
                {
                    break;
                }
            }
        }
    }

    fn launch_import(
        &self,
        owner: OwnerId,
        principal: &str,
        accepted: AcceptedImport,
        fence: ProcessingPublicationFence,
        recover_retry: bool,
        explicit_resume: bool,
    ) -> Result<Value, ProductError> {
        let runtime = self.runtime.as_ref().ok_or_else(|| {
            ProductError::new(
                ProductErrorKind::Unavailable,
                "governed capture processing runtime is not configured",
            )
        })?;
        let mut jobs = self.processing.0.lock().map_err(|_| unavailable())?;
        if let Some(active) = jobs.get(&owner).filter(|entry| !entry.job.is_finished()) {
            if active.import_id == accepted.id {
                return Ok(serde_json::json!({"import_id": accepted.id, "state": "running"}));
            }
            return Err(ProductError::new(
                ProductErrorKind::Conflict,
                "owner processing is already active",
            ));
        }
        let mut grants = vec![OwnerGrant::OperateRel(owner)];
        if let Some(phy) = accepted.destination {
            grants.push(OwnerGrant::OperatePhylactery(phy));
        }
        let mut instance = self.instance_with_principal(principal, grants)?;
        Arc::make_mut(&mut instance.inner).bind_processing_publication(fence.clone());
        let lifecycle = ImportLifecycle::new(self.directory.join("import-lifecycle-profile"))?;
        let request = ImportLifecycleRequest {
            owner,
            import_id: accepted.id.clone(),
            destination: accepted.destination,
            plan: ImportLifecyclePlan::default(),
            resume_paused: explicit_resume,
        };
        let prior = lifecycle.status(&instance, &request)?;
        if accepted.complete && prior.is_none() {
            // Do not manufacture a lifecycle for historical native completions.
            return Ok(serde_json::json!({"import_id": accepted.id, "state": "ready"}));
        }
        let background = prior
            .as_ref()
            .is_some_and(|status| status.disposition == ImportLifecycleDisposition::Complete);
        if !explicit_resume && let Some(status) = &prior {
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .ok()
                .and_then(|time| u64::try_from(time.as_millis()).ok())
                .unwrap_or(0);
            let should_run = if background {
                status.background.as_ref().is_some_and(|tail| {
                    !matches!(
                        tail.disposition,
                        ImportLifecycleDisposition::Complete
                            | ImportLifecycleDisposition::Held
                            | ImportLifecycleDisposition::Paused
                            | ImportLifecycleDisposition::Failed
                    ) && tail.dispatch_not_before_unix_ms.is_none_or(|at| at <= now)
                        && (tail.due_episodes != 0
                            || tail.next_retry_unix_ms.is_some_and(|at| at <= now)
                            || instance
                                .inner
                                .native_import_managed_ready(owner.into(), &accepted.id)
                                .unwrap_or(false))
                })
            } else {
                !matches!(
                    status.disposition,
                    ImportLifecycleDisposition::Paused
                        | ImportLifecycleDisposition::Held
                        | ImportLifecycleDisposition::Failed
                ) && status.retry_at_unix_ms.is_none_or(|at| at <= now)
            };
            if !should_run {
                return Ok(
                    serde_json::json!({"import_id":accepted.id,"state":if background {"foreground_complete"}else{"waiting"},"lifecycle":status}),
                );
            }
        }
        self.permit_import_dispatch(owner, &accepted, &fence, recover_retry)?;
        jobs.remove(&owner);
        // Admission was already checked under the original source publication
        // fence. Startup uses the same exact accepted import and source controls.
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let status = Arc::new(Mutex::new(prior));
        let thread_stop = stop.clone();
        let thread_status = status.clone();
        let runtime = runtime.clone();
        let worker = std::thread::Builder::new()
            .name("governed-import-lifecycle".into())
            .spawn(move || {
                let gateway = instance.gateway.clone();
                let observe =
                    |status: &ImportLifecycleStatus,
                     _: Option<&crate::ProcessingReport>,
                     _: Option<&crate::ManagedAuditStatus>| {
                        if let Ok(mut observed) = thread_status.lock() {
                            *observed = Some(status.clone());
                        }
                    };
                if background {
                    lifecycle.run_background(
                        &gateway,
                        &instance,
                        &runtime,
                        &request,
                        &thread_stop,
                        observe,
                    )
                } else {
                    lifecycle.run(
                        &gateway,
                        &instance,
                        &runtime,
                        &request,
                        &thread_stop,
                        observe,
                    )
                }
            })?;
        let job = RunningJob::Lifecycle(LifecycleJob {
            stop,
            worker: Some(worker),
            status,
        });
        let result = serde_json::json!({"import_id": accepted.id, "state": "running"});
        jobs.insert(
            owner,
            RunningImport {
                import_id: accepted.id,
                job,
            },
        );
        Ok(result)
    }

    fn accepted_import(
        &self,
        instance: &Instance,
        owner: OwnerId,
        import_id: Option<&str>,
        profile: &str,
        principal: &str,
    ) -> Result<Option<AcceptedImport>, ProductError> {
        let namespace = copied_scope(profile, "processing".into())?.namespace(principal);
        Ok(instance
            .inner
            .accepted_copied_import(owner.into(), import_id, &namespace)?
            .map(|(id, destination, complete)| AcceptedImport {
                id,
                destination: destination.map(Into::into),
                complete,
                namespace,
            }))
    }

    fn canonical_capture_identity(&self) -> (String, String) {
        let profile = self.profile().to_string();
        let principal = format!("governed:{profile}");
        (profile, principal)
    }

    fn phy_is_mounted(&self, owner: OwnerId) -> bool {
        self.gateway
            .record(owner)
            .is_ok_and(|(_, kind, mounted)| kind == OwnerKind::Phylactery && mounted)
    }
}

struct AcceptedImport {
    id: String,
    destination: Option<OwnerId>,
    complete: bool,
    namespace: String,
}
