//! Shared Entity stages over the accepted Memory outputs of a processing job.
mod extraction;
use crate::{
    GatewayError, Instance, LiveCounts, LiveStage, OwnerId, OwnerSessionError,
    insomnia_worker::{SharedEndpoint, now_ns},
    instance_processing::ProcessingLive,
};
use reliquary_application::{
    EntityMemoryMention, EntityOwnerSession, EntityResolutionProposal, EntityWorkflowError,
    PreparedEntityMention, TextField,
    live_processing::LiveStageProgress,
    prepare_memory_mention, prepare_phy_writer_mention,
    processing_plan::{ImportStage, StageState},
};
use reliquary_owner_session::{
    EntityMentionCommit, ManagementRead, PhyWriter, RelWriter,
    model::{
        EntityResolutionReason, MemoryEntityMentionKey, MemoryEntityResolutionStatus, MemoryError,
        MemoryId, MemoryRoutingField, MemoryTextField,
    },
};
use reliquary_switchboard::{DecisionEndpoint, GeneralEndpoint};
use std::collections::BTreeMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

pub(crate) type EntityTargets = Vec<(OwnerId, Vec<MemoryId>)>;

pub(crate) struct EntityStages<'a> {
    pub instance: &'a Instance,
    pub source: OwnerId,
    pub open_import: Option<&'a str>,
    pub stop: &'a AtomicBool,
    pub live: &'a ProcessingLive,
}

impl EntityStages<'_> {
    pub fn resolve(
        &self,
        targets: &EntityTargets,
        endpoint: Option<&Arc<dyn GeneralEndpoint>>,
        decision: Option<&Arc<dyn DecisionEndpoint>>,
        limit: usize,
        workers: usize,
    ) -> Result<(LiveStageProgress, Vec<MemoryEntityMentionKey>), GatewayError> {
        let (mut progress, work, mut local_mentions, mut owner_counts) = self
            .instance
            .entity_resolution_work(self.source, targets, limit)?;
        // Already committed mentions remain visible after a resume, while
        // absent extraction metadata means the mention denominator is unknown.
        for (owner, counts) in &owner_counts {
            self.live
                .owner(*owner == self.source, LiveStage::EntityResolution)
                .set_counts(LiveStage::EntityResolution, *counts);
        }
        if work.is_empty() || self.stopped() {
            return Ok((progress, local_mentions));
        }
        let Some(endpoint) = endpoint else {
            progress.state = StageState::NotConfigured;
            return Ok((progress, local_mentions));
        };
        // Owners are intentionally processed in order. Model calls never cross
        // the candidate evidence boundary, and publication is always serial.
        for group in work.chunk_by(|left, right| left.0 == right.0) {
            if self.stopped() {
                break;
            }
            let owner = group[0].0;
            let local = owner == self.source;
            let stage = LiveStage::EntityResolution;
            let status = self.live.owner(local, stage);
            let counts = owner_counts.get_mut(&owner).expect("owner work has counts");
            status.set_counts(stage, *counts);
            let endpoint = SharedEndpoint(ProcessingLive::general(
                status,
                stage,
                endpoint
                    .for_owner(owner.as_bytes())
                    .unwrap_or_else(|| endpoint.clone()),
            ));
            let decision = decision.map(|endpoint| {
                ProcessingLive::decision(
                    status,
                    stage,
                    endpoint
                        .for_owner(owner.as_bytes())
                        .unwrap_or_else(|| endpoint.clone()),
                )
            });
            let evaluate = |input: PreparedEntityMention| {
                input
                    .evaluate_with_processing_routes(endpoint.clone(), decision.clone())
                    .map_err(entity_inference_error)
            };
            for wave in group.chunks(workers.clamp(1, 16)) {
                if self.stopped() {
                    break;
                }
                let ready = wave
                    .iter()
                    .map(|(_, key, mention)| self.capture_mention(owner, *key, mention))
                    .collect::<Result<Vec<_>, _>>()?;
                let replies = evaluate_ordered(ready, &evaluate);
                let mut failure = None;
                // A later mention may depend on an earlier publication even if
                // its present candidate cut looks fresh. Drain all model calls,
                // but publish only a contiguous settled prefix. Retain errors
                // from the entire wave, including those after the first gap.
                let mut prefix_open = true;
                let provider_stopped = replies
                    .iter()
                    .any(|reply| matches!(reply, Err(GatewayError::EntityInference { .. })));
                for ((_, key, mention), reply) in wave.iter().zip(replies) {
                    if self.stopped() {
                        break;
                    }
                    let result = match reply {
                        Err(error) => Err(error),
                        Ok(_) if !prefix_open => continue,
                        Ok(Some((proposal, cut))) => self.settle_mention(
                            owner,
                            *key,
                            mention,
                            proposal,
                            cut,
                            &evaluate,
                            !provider_stopped && failure.is_none(),
                        ),
                        Ok(None) => Ok(true),
                    };
                    match result {
                        Ok(true) => {
                            counts.completed += 1;
                            counts.pending = counts.pending.map(|pending| pending - 1);
                            status.committed(stage, Some(*counts));
                            if local {
                                local_mentions.push(*key);
                            }
                            progress.pending -= 1;
                            progress.completed += 1;
                            progress
                                .work_ids
                                .retain(|id| id != &mention_id(owner, *key));
                        }
                        Ok(false) => prefix_open = false,
                        Err(error) => {
                            prefix_open = false;
                            retain_entity_failure(&mut failure, error);
                        }
                    }
                }
                if let Some(failure) = failure {
                    return Err(with_entity_counts(failure, &progress));
                }
                if !prefix_open {
                    progress.finish_status();
                    return Ok((progress, local_mentions));
                }
            }
        }
        progress.finish_status();
        Ok((progress, local_mentions))
    }

    fn capture_mention(
        &self,
        owner: OwnerId,
        key: MemoryEntityMentionKey,
        mention: &EntityMemoryMention,
    ) -> Result<Option<(PreparedEntityMention, EvidenceCut)>, GatewayError> {
        if owner == self.source {
            self.instance.with_writable_reliquary(owner, |rel| {
                prepare_at_cut(rel.management_read(), key, || {
                    prepare_memory_mention(EntityOwnerSession::Rel(rel), mention.clone())
                })
            })?
        } else {
            self.instance.authorize_routed_owners(self.source, owner)?;
            self.instance.with_entity_phy_writer(owner, |phy| {
                prepare_at_cut(phy.management_read()?, key, || {
                    prepare_phy_writer_mention(phy, mention.clone())
                })
            })?
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn settle_mention(
        &self,
        owner: OwnerId,
        key: MemoryEntityMentionKey,
        mention: &EntityMemoryMention,
        mut proposal: EntityResolutionProposal,
        mut cut: EvidenceCut,
        evaluate: &impl Fn(PreparedEntityMention) -> Result<EntityResolutionProposal, GatewayError>,
        allow_reevaluation: bool,
    ) -> Result<bool, GatewayError> {
        const MAX_REEVALUATIONS: usize = 2;
        for attempt in 0..=MAX_REEVALUATIONS {
            if self.stopped() {
                return Ok(false);
            }
            let command = proposal
                .clone()
                .into_mention_commit(now_ns())
                .map_err(entity_inference_error)?;
            // Refresh and compare inside the same writer fence as publication:
            // no competing publisher can slip between the check and write.
            let outcome = self.with_owner_writer(
                owner,
                |writer| {
                    let read = writer.read_session().management_read();
                    if let Some(outcome) = check_cut(read, key, cut, &proposal, || {
                        prepare_memory_mention(
                            EntityOwnerSession::Rel(writer.read_session()),
                            mention.clone(),
                        )
                    })? {
                        return Ok(outcome);
                    }
                    commit_fresh(command.clone(), |command| {
                        if let Some(id) = self.open_import {
                            writer.commit_native_import_entity_mention(id, command)
                        } else {
                            writer.commit_entity_mention(command)
                        }
                    })?;
                    Ok(Publication::Settled)
                },
                |writer| {
                    if let Some(outcome) =
                        check_cut(writer.management_read()?, key, cut, &proposal, || {
                            prepare_phy_writer_mention(writer, mention.clone())
                        })?
                    {
                        return Ok(outcome);
                    }
                    commit_fresh(command.clone(), |command| {
                        writer.commit_entity_mention(command)
                    })?;
                    Ok(Publication::Settled)
                },
            )?;
            match outcome {
                Publication::Settled => return Ok(true),
                Publication::Changed(_, _) if !allow_reevaluation => return Ok(false),
                Publication::Changed(_, _) if attempt == MAX_REEVALUATIONS => {
                    return Err(OwnerSessionError::ManagementStale.into());
                }
                Publication::Changed(input, fresh_cut) => {
                    proposal = evaluate(*input)?;
                    cut = fresh_cut;
                }
            }
        }
        unreachable!("bounded Entity reevaluation must settle, defer, or fail")
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Acquire)
    }

    fn with_owner_writer<T>(
        &self,
        target: OwnerId,
        rel: impl FnOnce(&mut RelWriter) -> Result<T, OwnerSessionError>,
        phy: impl FnOnce(&mut PhyWriter) -> Result<T, OwnerSessionError>,
    ) -> Result<T, GatewayError> {
        if target == self.source {
            return Ok(self.instance.with_rel_writer(self.source, rel)??);
        }
        self.instance.authorize_routed_owners(self.source, target)?;
        self.instance.with_rel_writer(self.source, |writer| {
            if let Some(id) = self.open_import {
                writer.validate_native_import_postprocessing(id)?;
                writer
                    .read_session()
                    .validate_copied_import_destination(id, Some(target.as_bytes()))?;
            } else {
                writer.validate_live_processing()?;
            }
            self.instance.authorize_routed_owners(self.source, target)?;
            Ok(self
                .instance
                .with_entity_phy_writer_in_fence(target, phy)??)
        })?
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct EvidenceCut {
    history: [u8; 32],
    file: (u64, u64),
    versions: (u64, u64, u64, u64),
    source_removals: u64,
}

impl From<&ManagementRead<'_>> for EvidenceCut {
    fn from(read: &ManagementRead<'_>) -> Self {
        Self {
            history: read.history_generation,
            file: read.file_identity,
            versions: read.versions(),
            source_removals: read
                .rel
                .map_or(0, |rel| rel.archive_source_removal_version()),
        }
    }
}

enum Publication {
    Settled,
    Changed(Box<PreparedEntityMention>, EvidenceCut),
}

fn prepare_at_cut(
    read: ManagementRead<'_>,
    key: MemoryEntityMentionKey,
    prepare: impl FnOnce() -> Result<PreparedEntityMention, EntityWorkflowError>,
) -> Result<Option<(PreparedEntityMention, EvidenceCut)>, GatewayError> {
    if read.mention(key).is_some() {
        return Ok(None);
    }
    validate_active_mention(&read, key)?;
    Ok(Some((
        prepare().map_err(entity_inference_error)?,
        (&read).into(),
    )))
}

fn validate_active_mention(
    read: &ManagementRead<'_>,
    key: MemoryEntityMentionKey,
) -> Result<(), OwnerSessionError> {
    let id = MemoryId(key.memory_id);
    if !read.memory_is_readable(id) || read.memory_record(id, None)?.archived {
        return Err(OwnerSessionError::ManagementStale);
    }
    Ok(())
}

/// None means the proposal's evidence is still current under this writer fence.
fn check_cut(
    read: ManagementRead<'_>,
    key: MemoryEntityMentionKey,
    cut: EvidenceCut,
    proposal: &EntityResolutionProposal,
    prepare: impl FnOnce() -> Result<PreparedEntityMention, EntityWorkflowError>,
) -> Result<Option<Publication>, OwnerSessionError> {
    if read.mention(key).is_some() {
        return Ok(Some(Publication::Settled));
    }
    validate_active_mention(&read, key)?;
    let current = (&read).into();
    if cut == current {
        return Ok(None);
    }
    let input = prepare().map_err(|error| match error {
        EntityWorkflowError::InvalidMention(_)
        | EntityWorkflowError::MemoryUnavailable
        | EntityWorkflowError::MemoryTombstoned
        | EntityWorkflowError::MemoryBodyUnavailable => OwnerSessionError::ManagementStale,
        error => OwnerSessionError::Record(error.to_string()),
    })?;
    Ok(
        (!proposal.matches_prepared(&input))
            .then(|| Publication::Changed(Box::new(input), current)),
    )
}

fn commit_fresh<T>(
    mut command: EntityMentionCommit,
    mut commit: impl FnMut(EntityMentionCommit) -> Result<T, OwnerSessionError>,
) -> Result<(), OwnerSessionError> {
    match commit(command.clone()) {
        Err(OwnerSessionError::ManagementConflict) if command.new_entity.is_some() => {
            // The fresh evaluation wanted distinct creation, but this store
            // disallows a duplicate normalized canonical/alias surface. An
            // unresolved mention is not an assertion of shared identity.
            command.new_entity = None;
            command.status = MemoryEntityResolutionStatus::Unresolved {
                reason: EntityResolutionReason::InsufficientEvidence,
            };
            commit(command).map(|_| ())
        }
        result => result.map(|_| ()),
    }
}

fn with_entity_counts(mut error: GatewayError, progress: &LiveStageProgress) -> GatewayError {
    if let GatewayError::EntityInference { counts, .. } = &mut error {
        *counts = Some(crate::LiveCounts {
            completed: progress.completed,
            pending: Some(progress.pending),
            partial: false,
        });
    }
    error
}

fn entity_inference_error(error: EntityWorkflowError) -> GatewayError {
    match error {
        EntityWorkflowError::Endpoint { failure, decision } => GatewayError::EntityInference {
            failure,
            stage: LiveStage::EntityResolution,
            route: if decision {
                crate::LiveRoute::Decision
            } else {
                crate::LiveRoute::General
            },
            counts: None,
        },
        EntityWorkflowError::InvalidMention(_)
        | EntityWorkflowError::MemoryUnavailable
        | EntityWorkflowError::MemoryTombstoned
        | EntityWorkflowError::MemoryBodyUnavailable => OwnerSessionError::ManagementStale.into(),
        error => OwnerSessionError::Record(error.to_string()).into(),
    }
}

fn retain_entity_failure(saved: &mut Option<GatewayError>, error: GatewayError) {
    let priority = |error: &GatewayError| match error {
        GatewayError::CredentialRevoked
        | GatewayError::UnauthorizedRel { .. }
        | GatewayError::UnauthorizedPhy { .. }
        | GatewayError::InvalidCredential
        | GatewayError::NativeImportConflict
        | GatewayError::OwnerSession(OwnerSessionError::ManagementConflict) => (8, None),
        GatewayError::EntityInference { failure, .. } => {
            let detail = crate::diagnostics::DiagnosticDetail::inference(*failure);
            let hard_provider_status = match failure {
                reliquary_switchboard::RuntimeEndpointFailure::HttpStatus(status) => {
                    matches!(status, 401 | 403 | 404 | 405)
                }
                reliquary_switchboard::RuntimeEndpointFailure::ProviderRejected(rejection) => {
                    matches!(rejection.status, 401 | 403 | 404 | 405)
                }
                _ => false,
            };
            let rank = if hard_provider_status {
                7
            } else if detail.blocks_provider() {
                6
            } else if !detail.is_processing_retry() {
                5
            } else if detail.pauses_provider() {
                4
            } else if matches!(
                failure,
                reliquary_switchboard::RuntimeEndpointFailure::LocalCapacityTimeout
            ) {
                2
            } else {
                3
            };
            (rank, detail.retry_delay())
        }
        _ => (1, None),
    };
    if saved
        .as_ref()
        .is_none_or(|prior| priority(&error) > priority(prior))
    {
        *saved = Some(error);
    }
}

type EvaluatedMention = Result<Option<(EntityResolutionProposal, EvidenceCut)>, GatewayError>;

fn evaluate_ordered(
    inputs: Vec<Option<(PreparedEntityMention, EvidenceCut)>>,
    evaluate: &(impl Fn(PreparedEntityMention) -> Result<EntityResolutionProposal, GatewayError> + Sync),
) -> Vec<EvaluatedMention> {
    let admission = reliquary_switchboard::ProviderWave::default();
    std::thread::scope(|scope| {
        inputs
            .into_iter()
            .map(|input| {
                input.map(|(input, cut)| {
                    let admission = admission.clone();
                    scope.spawn(move || {
                        admission.enter(|| evaluate(input).map(|proposal| Some((proposal, cut))))
                    })
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .map(|task| match task {
                Some(task) => task.join().unwrap_or_else(|_| {
                    Err(GatewayError::HostAdapter(
                        "Entity resolution worker panicked".into(),
                    ))
                }),
                None => Ok(None),
            })
            .collect()
    })
}

type MentionWork = (OwnerId, MemoryEntityMentionKey, EntityMemoryMention);

impl Instance {
    pub(crate) fn entity_resolution_work(
        &self,
        source: OwnerId,
        targets: &EntityTargets,
        limit: usize,
    ) -> Result<
        (
            LiveStageProgress,
            Vec<MentionWork>,
            Vec<MemoryEntityMentionKey>,
            BTreeMap<OwnerId, LiveCounts>,
        ),
        GatewayError,
    > {
        let mut progress = LiveStageProgress::new(ImportStage::Entity);
        let mut work = Vec::new();
        let mut local_mentions = Vec::new();
        let mut owner_counts = BTreeMap::new();
        for (owner, ids) in targets {
            let mut counts = LiveCounts {
                completed: 0,
                pending: Some(0),
                partial: false,
            };
            self.with_management_read(*owner, owner != &source, |read| {
                for &id in ids {
                    let record = match read.memory_record(id, None) {
                        Ok(record) => record,
                        Err(MemoryError::TerminalTombstone) => continue,
                        Err(error) => return Err(error.into()),
                    };
                    if record.archived || !read.memory_is_readable(id) {
                        continue;
                    }
                    let Some(route) = read.memory_routing_metadata(id) else {
                        progress.pending_work(crate::hex(&id.0));
                        counts.pending = None;
                        counts.partial = true;
                        continue;
                    };
                    for span in &route.mentions {
                        let (field, text_field) = match span.field {
                            MemoryRoutingField::Title => (MemoryTextField::Title, TextField::Title),
                            MemoryRoutingField::Content => {
                                (MemoryTextField::Content, TextField::Content)
                            }
                        };
                        let key = MemoryEntityMentionKey {
                            memory_id: id.0,
                            field,
                            start_byte: span.start_byte,
                            end_byte: span.end_byte,
                        };
                        if read.mention(key).is_some() {
                            progress.completed += 1;
                            counts.completed += 1;
                            if *owner == source {
                                local_mentions.push(key);
                            }
                            continue;
                        }
                        progress.pending_work(mention_id(*owner, key));
                        counts.pending = counts.pending.map(|pending| pending + 1);
                        if work.len() < limit {
                            work.push((
                                *owner,
                                key,
                                EntityMemoryMention {
                                    owner_id: owner.as_bytes(),
                                    memory_id: id,
                                    field: text_field,
                                    start_byte: span.start_byte as usize,
                                    end_byte: span.end_byte as usize,
                                    text: span.text.clone(),
                                },
                            ));
                        }
                    }
                }
                Ok::<_, OwnerSessionError>(())
            })??;
            owner_counts.insert(*owner, counts);
        }
        progress.finish_status();
        Ok((progress, work, local_mentions, owner_counts))
    }
}

fn mention_id(owner: OwnerId, key: MemoryEntityMentionKey) -> String {
    format!(
        "{}:{}:{:?}:{}:{}",
        crate::hex(&owner.as_bytes()),
        crate::hex(&key.memory_id),
        key.field,
        key.start_byte,
        key.end_byte
    )
}

#[test]
fn actual_provider_refusal_outranks_local_request_budget_failure() {
    use reliquary_switchboard::RuntimeEndpointFailure;
    let err = |failure| GatewayError::EntityInference {
        failure,
        stage: LiveStage::EntityResolution,
        route: crate::LiveRoute::Decision,
        counts: None,
    };
    let mut saved = Some(err(RuntimeEndpointFailure::InvalidConfiguration));
    retain_entity_failure(&mut saved, err(RuntimeEndpointFailure::HttpStatus(403)));
    assert!(matches!(
        saved,
        Some(GatewayError::EntityInference {
            failure: RuntimeEndpointFailure::HttpStatus(403),
            ..
        })
    ));
    retain_entity_failure(&mut saved, GatewayError::InvalidCredential);
    assert!(matches!(saved, Some(GatewayError::InvalidCredential)));
}
