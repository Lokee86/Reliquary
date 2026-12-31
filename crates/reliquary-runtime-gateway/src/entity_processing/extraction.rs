use super::EntityStages;
use super::EntityTargets;
use crate::{
    GatewayError, LiveCounts, LiveStage, OwnerSessionError,
    diagnostics::{OperationReference, with_operation_reference},
    instance_processing::ProcessingLive,
};
use reliquary_application::{
    EntityExtractionError, EntityExtractionInput, MAX_ENTITY_EXTRACTION_BATCH,
    extract_memory_mentions_partial,
    live_processing::LiveStageProgress,
    processing_plan::{ImportStage, StageState},
};
use reliquary_owner_session::model::MemoryError;
use reliquary_switchboard::{GeneralEndpoint, RuntimeEndpointFailure};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

impl EntityStages<'_> {
    pub fn extract(
        &self,
        targets: &EntityTargets,
        endpoint: Option<&Arc<dyn GeneralEndpoint>>,
        mut limit: usize,
        workers: usize,
    ) -> Result<LiveStageProgress, GatewayError> {
        let mut progress = LiveStageProgress::new(ImportStage::EntityExtraction);
        let mut needs_retry = false;
        for (owner, ids) in targets {
            let completed_before = progress.completed;
            let pending =
                self.instance
                    .with_management_read(*owner, owner != &self.source, |read| {
                        let mut pending = Vec::new();
                        for &id in ids {
                            let record = match read.memory_record(id, None) {
                                Ok(record) => record,
                                Err(MemoryError::TerminalTombstone) => continue,
                                Err(error) => return Err(error.into()),
                            };
                            if record.archived || !read.memory_is_readable(id) {
                                continue;
                            }
                            if read.memory_routing_metadata(id).is_some() {
                                progress.completed += 1;
                            } else {
                                progress.pending_work(crate::hex(&id.0));
                                pending.push(id);
                            }
                        }
                        Ok::<_, OwnerSessionError>(pending)
                    })??;
            let status = self
                .live
                .owner(*owner == self.source, LiveStage::EntityExtraction);
            let mut counts = LiveCounts {
                completed: progress.completed - completed_before,
                pending: Some(pending.len()),
                partial: false,
            };
            status.set_counts(LiveStage::EntityExtraction, counts);
            if pending.is_empty() || limit == 0 || self.stopped() {
                continue;
            }
            let Some(endpoint) = endpoint else {
                progress.state = StageState::NotConfigured;
                return Ok(progress);
            };
            let endpoint = endpoint
                .for_owner(owner.as_bytes())
                .unwrap_or_else(|| endpoint.clone());
            let endpoint = ProcessingLive::general(status, LiveStage::EntityExtraction, endpoint);
            let advertised = endpoint.parallelism().unwrap_or(usize::MAX).max(1);
            let workers = workers.clamp(1, MAX_EXTRACTION_WORKERS).min(advertised);
            let mut failure = None;
            run_parallel_extraction(
                &pending[..pending.len().min(limit)],
                workers,
                self.stop,
                |batch| {
                    let input =
                        self.instance
                            .with_management_read(*owner, owner != &self.source, |read| {
                                batch
                                    .iter()
                                    .map(|&memory_id| {
                                        let (record, body) =
                                            read.memory_projection(memory_id, None)?;
                                        if record.archived {
                                            return Err(OwnerSessionError::ManagementStale);
                                        }
                                        Ok(EntityExtractionInput {
                                            memory_id,
                                            body_id: record.body_id,
                                            body: body
                                                .ok_or(OwnerSessionError::ManagementStale)?
                                                .into_owned(),
                                        })
                                    })
                                    .collect::<Result<Vec<_>, OwnerSessionError>>()
                            });
                    match input {
                        Ok(Ok(input)) => {
                            let (rows, result) =
                                extract_memory_mentions_partial(endpoint.as_ref(), &input);
                            (rows, result.map_err(extraction_failure))
                        }
                        Ok(Err(error)) => (Vec::new(), Err(error.into())),
                        Err(error) => (Vec::new(), Err(error)),
                    }
                },
                |len, (rows, result)| {
                    needs_retry |= rows.len() < len;
                    if let Err(error) = result {
                        remember_extraction_failure(&mut failure, error);
                    }
                    // Only this coordinator publishes, through the existing owner gates.
                    // A failed batch never discards successful in-flight siblings.
                    if !self.stopped() {
                        for route in rows {
                            let work_id = crate::hex(&route.memory_id.0);
                            let written = self.with_owner_writer(
                                *owner,
                                |writer| {
                                    if let Some(id) = self.open_import {
                                        writer
                                            .publish_native_import_memory_routing(id, route.clone())
                                    } else {
                                        writer.publish_memory_routing(route.clone())
                                    }
                                },
                                |writer| writer.publish_memory_routing(route.clone()),
                            );
                            if let Err(error) = written {
                                remember_extraction_failure(&mut failure, error);
                                continue;
                            }
                            progress.pending -= 1;
                            progress.completed += 1;
                            progress.work_ids.retain(|id| id != &work_id);
                            limit -= 1;
                            counts.completed += 1;
                            counts.pending = counts.pending.map(|pending| pending - 1);
                            status.committed(LiveStage::EntityExtraction, Some(counts));
                        }
                    }
                    failure.is_some()
                },
            );
            if let Some(error) = failure {
                let mut current = LiveStageProgress::new(ImportStage::EntityExtraction);
                let scanned = targets.iter().try_for_each(|(owner, ids)| {
                    self.instance.with_management_read(
                        *owner,
                        owner != &self.source,
                        |read| {
                            for &id in ids {
                                let record = match read.memory_record(id, None) {
                                    Ok(record) => record,
                                    Err(MemoryError::TerminalTombstone) => continue,
                                    Err(error) => return Err(OwnerSessionError::from(error)),
                                };
                                if record.archived || !read.memory_is_readable(id) {
                                    continue;
                                }
                                if read.memory_routing_metadata(id).is_some() {
                                    current.completed += 1;
                                } else {
                                    current.pending += 1;
                                }
                            }
                            Ok::<_, OwnerSessionError>(())
                        },
                    )??;
                    Ok::<_, GatewayError>(())
                });
                return Err(if scanned.is_ok() {
                    super::with_entity_counts(error, &current)
                } else {
                    error
                });
            }
        }
        progress.finish_status();
        if needs_retry {
            progress.state = StageState::Deferred;
        }
        Ok(progress)
    }
}

const MAX_EXTRACTION_WORKERS: usize = 16;

fn extraction_failure(error: EntityExtractionError) -> GatewayError {
    match error {
        EntityExtractionError::Endpoint(error) => GatewayError::EntityInference {
            failure: RuntimeEndpointFailure::from(&error),
            stage: LiveStage::EntityExtraction,
            route: crate::LiveRoute::General,
            counts: None,
        },
        other => OwnerSessionError::Record(other.to_string()).into(),
    }
}

fn remember_extraction_failure(slot: &mut Option<GatewayError>, error: GatewayError) {
    super::retain_entity_failure(slot, error);
}

// Keep bounded inference outside owner writer leases. The calling thread drains
// all completed results even when a worker asks the pool to stop taking jobs.
fn run_parallel_extraction<T: Sync, R: Send, E: Send>(
    input: &[T],
    workers: usize,
    stop: &AtomicBool,
    evaluate: impl Fn(&[T]) -> (R, Result<(), E>) + Sync,
    mut consume: impl FnMut(usize, (R, Result<(), E>)) -> bool,
) {
    let batches = input.chunks(MAX_ENTITY_EXTRACTION_BATCH);
    let workers = workers.min(batches.len());
    if workers <= 1 {
        for batch in batches {
            if stop.load(Ordering::Acquire) {
                break;
            }
            let result = evaluate(batch);
            let failed = result.1.is_err();
            if consume(batch.len(), result) || failed {
                break;
            }
        }
        return;
    }
    let admission = reliquary_switchboard::ProviderWave::default();
    let halt = AtomicBool::new(false);
    let index = AtomicUsize::new(0);
    let reference = OperationReference::current_or_new();
    std::thread::scope(|scope| {
        let (send, receive) = std::sync::mpsc::sync_channel(workers);
        for _ in 0..workers {
            let send = send.clone();
            let index = &index;
            let halt = &halt;
            let evaluate = &evaluate;
            let batches = batches.clone();
            let admission = admission.clone();
            scope.spawn(move || {
                admission.enter(|| {
                    with_operation_reference(reference, || {
                        while !stop.load(Ordering::Acquire) && !halt.load(Ordering::Acquire) {
                            let Some(batch) =
                                batches.clone().nth(index.fetch_add(1, Ordering::Relaxed))
                            else {
                                break;
                            };
                            if stop.load(Ordering::Acquire) || halt.load(Ordering::Acquire) {
                                break;
                            }
                            let result = evaluate(batch);
                            if result.1.is_err() {
                                halt.store(true, Ordering::Release);
                            }
                            if send.send((batch.len(), result)).is_err() {
                                break;
                            }
                        }
                    })
                });
            });
        }
        drop(send);
        for (len, result) in receive {
            if consume(len, result) {
                halt.store(true, Ordering::Release);
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Barrier;

    #[test]
    fn hard_failure_drains_partial_and_running_sibling_on_the_coordinator() {
        let input: Vec<_> = (0..32).collect();
        let started = AtomicUsize::new(0);
        let concurrent = Barrier::new(2);
        let saw_failure = AtomicBool::new(false);
        let coordinator = std::thread::current().id();
        let mut committed = Vec::new();
        run_parallel_extraction(
            &input,
            2,
            &AtomicBool::new(false),
            |batch| {
                started.fetch_add(1, Ordering::SeqCst);
                concurrent.wait();
                if batch[0] == 0 {
                    // Earlier split branch already validated one Memory.
                    (vec![0], Err(429_u16))
                } else {
                    while !saw_failure.load(Ordering::Acquire) {
                        std::thread::yield_now();
                    }
                    (batch.to_vec(), Ok(()))
                }
            },
            |len, (rows, status)| {
                assert_eq!(std::thread::current().id(), coordinator);
                assert_eq!(len, MAX_ENTITY_EXTRACTION_BATCH);
                committed.extend(rows);
                if status == Err(429) {
                    saw_failure.store(true, Ordering::Release);
                }
                status.is_err()
            },
        );
        assert_eq!(started.load(Ordering::SeqCst), 2);
        assert_eq!(committed, [0, 8, 9, 10, 11, 12, 13, 14, 15]);
    }

    #[test]
    fn partial_last_batch_uses_its_real_length() {
        let mut lengths = Vec::new();
        run_parallel_extraction(
            &[0; 17],
            4,
            &AtomicBool::new(false),
            |batch| (batch.len(), Ok::<(), ()>(())),
            |expected, (actual, result)| {
                assert_eq!(result, Ok(()));
                assert_eq!(expected, actual);
                lengths.push(actual);
                false
            },
        );
        lengths.sort_unstable();
        assert_eq!(lengths, [1, 8, 8]);
    }
}
