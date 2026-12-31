//! Actual evaluated foreign Dream stage over the existing organization model.
use crate::dream_batch_workflow::{
    PreparedDreamBatch, prepare_dream_batch, prepare_dream_batch_cut,
};
use crate::{DreamWorkflowError, EntityOwnerSession};
use reliquary_dream::{
    DreamCandidateConfig, DreamClassifier, DreamVerificationPolicy, DreamVerifier, LifecycleIntent,
};
use reliquary_owner_session::{
    DreamBatchCut, PhyWriter, RelWriter,
    model::{CompatibilityProfileId, MemoryId},
    records::foreign_memory::ForeignDreamBegin,
};
use reliquary_switchboard::GeneralEndpoint;

pub enum ForeignDreamWriter<'a> {
    Rel(&'a mut RelWriter),
    Phy(&'a mut PhyWriter),
}
impl ForeignDreamWriter<'_> {
    fn read(&self) -> EntityOwnerSession<'_> {
        match self {
            Self::Rel(w) => EntityOwnerSession::Rel(w.read_session()),
            Self::Phy(w) => EntityOwnerSession::MountedPhy(w),
        }
    }
    fn published(&self, id: [u8; 32]) -> bool {
        match self {
            Self::Rel(w) => w.dream_batch_published(id),
            Self::Phy(w) => w.dream_batch_published(id),
        }
    }
    fn begin(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
        profile: CompatibilityProfileId,
        candidates: &[MemoryId],
    ) -> Result<ForeignDreamBegin, DreamWorkflowError> {
        match self {
            Self::Rel(w) => w.begin_foreign_dream(principal, cohort, source, profile, candidates),
            Self::Phy(w) => w.begin_foreign_dream(principal, cohort, source, profile, candidates),
        }
        .map_err(write_error)
    }
    fn commit(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        cut: DreamBatchCut,
    ) -> Result<bool, DreamWorkflowError> {
        match self {
            Self::Rel(w) => w.commit_foreign_dream_batch(principal, cohort, cut),
            Self::Phy(w) => w.commit_foreign_dream_batch(principal, cohort, cut),
        }
        .map_err(write_error)
    }
    fn settle(
        &mut self,
        principal: &str,
        cohort: [u8; 32],
        source: MemoryId,
    ) -> Result<bool, DreamWorkflowError> {
        match self {
            Self::Rel(w) => w.settle_foreign_dream(principal, cohort, source),
            Self::Phy(w) => w.settle_foreign_dream(principal, cohort, source),
        }
        .map_err(write_error)
    }
}
fn write_error(error: reliquary_owner_session::OwnerSessionError) -> DreamWorkflowError {
    DreamWorkflowError::OwnerWrite(error.to_string())
}
fn read_error(error: reliquary_owner_session::OwnerSessionError) -> DreamWorkflowError {
    DreamWorkflowError::OwnerRead(error.to_string())
}

pub struct PreparedForeignDream {
    begin: ForeignDreamBegin,
    batch: PreparedDreamBatch,
}
pub struct EvaluatedForeignDream {
    begin: ForeignDreamBegin,
    cut: DreamBatchCut,
}
impl PreparedForeignDream {
    pub fn frontier(&self) -> &ForeignDreamBegin {
        &self.begin
    }
    /// Ordinary classifier and verifier, retaining their division of concerns.
    /// A genuinely empty frontier needs no model calls but still promotes the
    /// extracted source via the same owner-validated lifecycle publication.
    pub fn evaluate<C: GeneralEndpoint, V: GeneralEndpoint>(
        self,
        classifier: &DreamClassifier<C>,
        verifier: &DreamVerifier<V>,
        policy: DreamVerificationPolicy,
        updated_at_ns: i64,
    ) -> Result<EvaluatedForeignDream, DreamWorkflowError> {
        let mut draft = self
            .batch
            .evaluate_for_processing(classifier, verifier, policy)?;
        if !draft.pending_pairs().is_empty() {
            return Err(DreamWorkflowError::IncompleteFrontier);
        }
        if !draft
            .plan
            .lifecycle_intents
            .iter()
            .any(|intent| intent.memory_id == self.begin.source.id)
        {
            draft.plan.lifecycle_intents.push(LifecycleIntent {
                memory_id: self.begin.source.id,
                lifecycle_state: "knowledge".into(),
                archived: false,
                superseded_by: None,
            });
        }
        let cut = prepare_dream_batch_cut(
            self.begin.owner,
            self.begin.publication,
            &draft,
            updated_at_ns,
        )?;
        Ok(EvaluatedForeignDream {
            begin: self.begin,
            cut,
        })
    }
}
/// Rank against the destination profile and only eligible settled memories.
/// An existing frontier resumes its exact candidates; if the evaluated batch
/// already published, finish its separate receipt without repeating LLM calls.
pub fn prepare_foreign_dream(
    writer: &mut ForeignDreamWriter<'_>,
    principal: &str,
    cohort: [u8; 32],
    source: MemoryId,
    profile: CompatibilityProfileId,
    config: DreamCandidateConfig,
) -> Result<Option<PreparedForeignDream>, DreamWorkflowError> {
    let previous = {
        let owner = writer.read();
        let read = owner.management_read().map_err(read_error)?;
        if read.foreign_dream_settled(source) {
            return Ok(None);
        }
        read.foreign_dream_begin(source).cloned()
    };
    if let Some(begin) = &previous {
        if begin.cohort != cohort || begin.profile != profile {
            return Err(DreamWorkflowError::StaleSnapshot);
        }
        if writer.published(begin.publication) {
            writer.settle(principal, cohort, source)?;
            return Ok(None);
        }
    }
    let candidates = if let Some(begin) = previous {
        begin.candidates.iter().map(|c| c.id).collect()
    } else {
        let owner = writer.read();
        let read = owner.management_read().map_err(read_error)?;
        crate::dream_candidates::ranked_owner_dream_candidates_filtered(
            &owner,
            owner.owner_id(),
            source,
            profile,
            config,
            |id| read.foreign_dream_candidate_ready(id),
        )?
        .0
    };
    let begin = writer.begin(principal, cohort, source, profile, &candidates)?;
    let owner = writer.read();
    let batch = prepare_dream_batch(&owner, begin.owner, source, &candidates)?;
    Ok(Some(PreparedForeignDream { begin, batch }))
}
pub fn commit_foreign_dream(
    writer: &mut ForeignDreamWriter<'_>,
    principal: &str,
    evaluated: EvaluatedForeignDream,
) -> Result<bool, DreamWorkflowError> {
    let begin = evaluated.begin;
    if writer.read().owner_id() != begin.owner {
        return Err(DreamWorkflowError::OwnerMismatch);
    }
    // The owner validates the exact previously authorized foreign frontier.
    // The commit itself requires an admitted publication ID, and settlement
    // separately checks the authorized original cohort operator.
    if !writer.published(begin.publication) {
        writer.commit(principal, begin.cohort, evaluated.cut)?;
    }
    writer.settle(principal, begin.cohort, begin.source.id)
}
