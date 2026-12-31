use super::*;
use serde_json::Value;

pub const REL_VERIFICATION_ATTEMPT_LIMIT: u32 = 4;

/// Only fixed classifications are persisted, never prompt or response text.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum RelVerificationCategory {
    ProviderSchema,
    ReplySchema,
    CheckCount,
    CheckBinding,
    CheckValue,
    Replacement,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct RelVerificationFailure {
    pub category: RelVerificationCategory,
    pub attempts: u32,
}
impl RelVerificationFailure {
    pub fn held(self) -> bool {
        self.attempts >= REL_VERIFICATION_ATTEMPT_LIMIT
    }
}

impl EgoPendingWork {
    pub(crate) fn require_rel_batches(
        &self,
        run: EgoRun,
        batches: &[&AcceptedEgoBatch],
    ) -> Result<(), EgoPendingError> {
        let stored: Option<(Vec<u8>, bool)> = self
            .connection
            .query_row(
                "SELECT binding, sealed FROM ego_run WHERE id = ?1",
                [run.id().as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let binding = serde_json::to_vec(&run).map_err(|_| EgoPendingError::Codec)?;
        if !stored.is_some_and(|(stored, sealed)| stored == binding && sealed) {
            return Err(EgoPendingError::InvalidBinding);
        }
        let mut statement = self.connection.prepare(
            "SELECT sequence, id, candidates FROM ego_batch WHERE run_id = ?1 ORDER BY sequence",
        )?;
        let mut rows = statement.query_map([run.id().as_slice()], batch_row)?;
        for claimed in batches {
            let actual = rows.next().ok_or(EgoPendingError::InvalidBinding)??;
            let actual = decode_batch(run, actual)?;
            if actual.sequence != claimed.sequence
                || actual.id != claimed.id
                || actual.candidates != claimed.candidates
            {
                return Err(EgoPendingError::InvalidBinding);
            }
        }
        if rows.next().transpose()?.is_some() {
            return Err(EgoPendingError::InvalidBinding);
        }
        Ok(())
    }

    pub(crate) fn stage(
        &self,
        run: EgoRun,
        key: [u8; 32],
    ) -> Result<Option<Value>, EgoPendingError> {
        self.ensure_rel_stage_table()?;
        let reply: Option<Vec<u8>> = self
            .connection
            .query_row(
                "SELECT reply FROM ego_rel_stage WHERE run_id = ?1 AND fingerprint = ?2",
                params![run.id().as_slice(), key.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        reply
            .as_deref()
            .map(|bytes| serde_json::from_slice(bytes).map_err(|_| EgoPendingError::Codec))
            .transpose()
    }

    /// Retain only a fully validated stage result. If concurrent responses
    /// differ, the first accepted result remains the one used on retry.
    pub(crate) fn accept_stage(
        &mut self,
        run: EgoRun,
        key: [u8; 32],
        value: &Value,
    ) -> Result<(), EgoPendingError> {
        self.ensure_rel_stage_table()?;
        let bytes = serde_json::to_vec(value).map_err(|_| EgoPendingError::Codec)?;
        let transaction = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let existing: Option<Vec<u8>> = transaction
            .query_row(
                "SELECT reply FROM ego_rel_stage WHERE run_id = ?1 AND fingerprint = ?2",
                params![run.id().as_slice(), key.as_slice()],
                |row| row.get(0),
            )
            .optional()?;
        if let Some(previous) = existing {
            return if previous == bytes {
                Ok(())
            } else {
                Err(EgoPendingError::InvalidBinding)
            };
        }
        if !ensure_run(&transaction, run)? {
            return Err(EgoPendingError::InvalidBinding);
        }
        transaction.execute(
            "INSERT INTO ego_rel_stage (run_id, fingerprint, reply) VALUES (?1, ?2, ?3)",
            params![run.id().as_slice(), key.as_slice(), bytes],
        )?;
        transaction.commit()?;
        Ok(())
    }

    /// Retry only an exact, previously persisted PHY verification hold.
    /// Non-null accepted replies and the sealed discovery batches are retained.
    pub(crate) fn retry_held_phy_stage(
        &mut self,
        run: EgoRun,
        key: [u8; 32],
    ) -> Result<bool, EgoPendingError> {
        if run.phy != run.source.owner_id
            || !matches!(
                run.kind,
                EgoRunKind::PhyBootstrap
                    | EgoRunKind::PhyRefresh
                    | EgoRunKind::PhySharedBootstrap
                    | EgoRunKind::PhySharedRefresh
            )
        {
            return Err(EgoPendingError::InvalidBinding);
        }
        self.ensure_rel_stage_table()?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !ensure_run(&tx, run)? {
            return Err(EgoPendingError::InvalidBinding);
        }
        let removed = tx.execute(
            "DELETE FROM ego_rel_stage WHERE run_id = ?1 AND fingerprint = ?2 AND reply = ?3",
            params![run.id().as_slice(), key.as_slice(), b"null".as_slice()],
        )?;
        tx.commit()?;
        Ok(removed == 1)
    }
    pub(crate) fn verification_failure(
        &self,
        run: EgoRun,
        key: [u8; 32],
    ) -> Result<Option<RelVerificationFailure>, EgoPendingError> {
        self.ensure_rel_stage_table()?;
        let failure: Option<(Vec<u8>, u32)> = self
            .connection
            .query_row(
                "SELECT category, attempts FROM ego_rel_verification_failure
             WHERE run_id = ?1 AND fingerprint = ?2",
                params![run.id().as_slice(), key.as_slice()],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        failure
            .map(|(category, attempts)| {
                if attempts == 0 || attempts > REL_VERIFICATION_ATTEMPT_LIMIT {
                    return Err(EgoPendingError::Codec);
                }
                Ok(RelVerificationFailure {
                    category: serde_json::from_slice(&category)
                        .map_err(|_| EgoPendingError::Codec)?,
                    attempts,
                })
            })
            .transpose()
    }

    pub(crate) fn record_verification_failure(
        &mut self,
        run: EgoRun,
        key: [u8; 32],
        category: RelVerificationCategory,
    ) -> Result<RelVerificationFailure, EgoPendingError> {
        self.ensure_rel_stage_table()?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !ensure_run(&tx, run)? {
            return Err(EgoPendingError::InvalidBinding);
        }
        let category_bytes = serde_json::to_vec(&category).map_err(|_| EgoPendingError::Codec)?;
        tx.execute(
            "INSERT INTO ego_rel_verification_failure (run_id, fingerprint, category, attempts)
             VALUES (?1, ?2, ?3, 1)
             ON CONFLICT (run_id, fingerprint) DO UPDATE
             SET category = excluded.category, attempts = attempts + 1
             WHERE attempts < ?4",
            params![
                run.id().as_slice(),
                key.as_slice(),
                category_bytes,
                REL_VERIFICATION_ATTEMPT_LIMIT
            ],
        )?;
        tx.commit()?;
        self.verification_failure(run, key)?
            .ok_or(EgoPendingError::InvalidBinding)
    }

    /// Explicit operator review/retry of the sealed REL run. Does not delete
    /// accepted stages, candidates, embeddings, or any other owner's failure.
    pub fn retry_held_rel_verification(&mut self, run: EgoRun) -> Result<usize, EgoPendingError> {
        self.ensure_rel_stage_table()?;
        let tx = self
            .connection
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        if !ensure_run(&tx, run)? {
            return Err(EgoPendingError::InvalidBinding);
        }
        let changed = tx.execute(
            "DELETE FROM ego_rel_verification_failure WHERE run_id = ?1 AND attempts >= ?2",
            params![run.id().as_slice(), REL_VERIFICATION_ATTEMPT_LIMIT],
        )?;
        tx.commit()?;
        Ok(changed)
    }

    fn ensure_rel_stage_table(&self) -> Result<(), EgoPendingError> {
        self.connection.execute_batch(
            "CREATE TABLE IF NOT EXISTS ego_rel_stage (
                run_id BLOB NOT NULL REFERENCES ego_run(id) ON DELETE CASCADE,
                fingerprint BLOB NOT NULL,
                reply BLOB NOT NULL,
                PRIMARY KEY (run_id, fingerprint)
            );
            CREATE TABLE IF NOT EXISTS ego_rel_verification_failure (
                run_id BLOB NOT NULL REFERENCES ego_run(id) ON DELETE CASCADE,
                fingerprint BLOB NOT NULL,
                category BLOB NOT NULL,
                attempts INTEGER NOT NULL CHECK (attempts > 0 AND attempts <= 4),
                PRIMARY KEY (run_id, fingerprint)
            );",
        )?;
        Ok(())
    }
}
