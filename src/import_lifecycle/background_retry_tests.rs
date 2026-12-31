use super::*;
use crate::DiagnosticCode;
use reliquary_application::processing_plan::{InsomniaProgress, StageProgress};

fn checkpoint() -> BackgroundCheckpoint {
    BackgroundCheckpoint {
        last_reconciled_episodes: 1,
        reconciling_episodes: None,
        phase: ImportLifecyclePhase::Native,
        disposition: ImportLifecycleDisposition::Deferred,
        diagnostic_code: None,
        retry_counts: BTreeMap::new(),
        retry_at_unix_ms: None,
        perception_outcomes: std::array::from_fn(|_| ManagedOwnerOutcome::not_requested()),
        ego_outcomes: std::array::from_fn(|_| ManagedOwnerOutcome::not_requested()),
        perception_receipt: None,
        ego_receipt: None,
    }
}
fn report() -> ProcessingReport {
    ProcessingReport {
        state: ProcessingState::Deferred,
        import_id: Some("fixture".into()),
        insomnia: InsomniaProgress {
            complete: 2,
            ..Default::default()
        },
        stages: vec![StageProgress {
            stage: ImportStage::Vectors,
            state: StageState::Deferred,
            required: true,
            completed: 1,
        }],
        retry: Some(DiagnosticDetail::new(DiagnosticCode::ProcessingRetry)),
        provider_retry_ms: None,
        blocked: None,
        live_stages: vec![],
    }
}
#[test]
fn native_background_stage_retry_is_bounded_and_deadline_respects_provider() {
    let mut checkpoint = checkpoint();
    let mut report = report();
    report.provider_retry_ms = Some(7_000);
    record_native_background_outcome(&mut checkpoint, &report, 10_000);
    assert_eq!(checkpoint.retry_at_unix_ms, Some(17_000));
    assert_eq!(checkpoint.retry_counts["native_vectors"], 1);
    report.provider_retry_ms = None;
    record_native_background_outcome(&mut checkpoint, &report, 17_000);
    assert_eq!(checkpoint.retry_at_unix_ms, Some(19_000));
    record_native_background_outcome(&mut checkpoint, &report, 19_000);
    assert_eq!(checkpoint.retry_at_unix_ms, Some(23_000));
    record_native_background_outcome(&mut checkpoint, &report, 23_000);
    assert_eq!(checkpoint.retry_counts["native_vectors"], MAX_RETRIES);
    assert_eq!(checkpoint.disposition, ImportLifecycleDisposition::Held);
    assert_eq!(checkpoint.retry_at_unix_ms, None);
}
#[test]
fn native_background_episode_retry_has_its_own_budget_and_hard_hold_does_not_spin() {
    let mut checkpoint = checkpoint();
    let mut report = report();
    report.stages.clear();
    report.retry = None;
    report.insomnia.retrying = 1;
    report.insomnia.next_retry_ms = Some(20_000);
    record_native_background_outcome(&mut checkpoint, &report, 10_000);
    assert_eq!(checkpoint.retry_at_unix_ms, Some(30_000));
    assert!(checkpoint.retry_counts.is_empty());
    report.state = ProcessingState::Held;
    report.insomnia.next_retry_ms = None;
    record_native_background_outcome(&mut checkpoint, &report, 30_000);
    assert_eq!(checkpoint.disposition, ImportLifecycleDisposition::Held);
    assert!(checkpoint.diagnostic_code.is_some());
}
