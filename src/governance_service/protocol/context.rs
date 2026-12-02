//! Wire operations for the existing scoped Memory Context controller.

use super::super::context::GovernedContextTurn;
use super::*;
use crate::{
    EarlierMemoryContextPackage, MemoryContextClock, MemoryContextFollowUp,
    MemoryContextProjection, MemoryDeliveryOperation, MemoryDeliveryReceipt,
};
use std::sync::Arc;

const MAX_TURNS: usize = 512;

/// A service-issued handle for one receiving host turn.
#[derive(Clone, Copy, Deserialize, Eq, Hash, PartialEq, Serialize)]
pub struct GovernedContextId(Uuid);

/// Memory Context operations with the same delivery and exact-source boundary
/// as its in-process API.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum GovernedContextOperation {
    Notice {
        prompt: String,
    },
    Retrieve {
        question: String,
        earlier: Vec<(EarlierMemoryContextPackage, MemoryDeliveryOperation)>,
        request_time_ns: i64,
        calendar_zone: String,
    },
    Exact {
        kind: MemoryContextFollowUp,
        reference: String,
    },
    Projection {
        result_id: String,
    },
    Prepare {
        projections: Vec<MemoryContextProjection>,
    },
    Resolve {
        stable_id: String,
        payload_digest: [u8; 32],
        confirmed_consumption: bool,
    },
    HasExactTools,
    Close,
}

pub(super) struct ContextSlot {
    key: [u8; 32],
    session: GovernedPhySession,
    turn: Arc<Mutex<GovernedContextTurn>>,
}

impl GovernedDaemon {
    pub(super) fn begin_memory_context(
        &self,
        token: &str,
        target: GovernedRelTarget,
        conversation: &str,
        turn: &str,
    ) -> Result<Value, ProductError> {
        let session = self.session(token)?;
        let ctx = self
            .service
            .begin_context(&session, target, conversation, turn)?;
        let mut turns = self.turns.lock().map_err(|_| unavailable())?;
        turns.retain(|_, entry| entry.session.is_unexpired());
        if turns.len() >= MAX_TURNS {
            return Err(unavailable());
        }
        let id = GovernedContextId(Uuid::new_v4());
        let actor = session.actor;
        self.service
            .catalog
            .with_admitted_publication(&actor, |_| {
                if !session.is_unexpired() {
                    return Err(crate::governance_handoff::revoked());
                }
                turns.insert(
                    id,
                    ContextSlot {
                        key: *blake3::hash(token.as_bytes()).as_bytes(),
                        session,
                        turn: Arc::new(Mutex::new(ctx)),
                    },
                );
                encode(id)
            })
            .map_err(policy_error)?
    }

    pub(super) fn memory_context(
        &self,
        token: &str,
        id: GovernedContextId,
        operation: GovernedContextOperation,
    ) -> Result<Value, ProductError> {
        let session = self.session(token)?;
        self.service.check_session(&session)?;
        let key = blake3::hash(token.as_bytes());
        let turn = {
            let mut turns = self.turns.lock().map_err(|_| unavailable())?;
            let entry = turns
                .get(&id)
                .filter(|entry| {
                    entry.session.is_unexpired() && blake3::Hash::from_bytes(entry.key) == key
                })
                .ok_or_else(denied)?;
            if matches!(operation, GovernedContextOperation::Close) {
                turns.remove(&id);
                return Ok(Value::Null);
            }
            Arc::clone(&entry.turn)
        };

        let mut turn = turn.lock().map_err(|_| unavailable())?;
        let service = &self.service;
        use GovernedContextOperation::*;
        match operation {
            Notice { prompt } => turn.notice(service, &prompt, encode)?,
            Retrieve {
                question,
                earlier,
                request_time_ns,
                calendar_zone,
            } => {
                let clock = MemoryContextClock {
                    request_time_ns,
                    calendar_zone: &calendar_zone,
                };
                turn.retrieve(service, &question, &earlier, clock, encode)?
            }
            Exact { kind, reference } => turn.exact(service, kind, &reference, encode)?,
            Projection { result_id } => turn.projection(service, &result_id, encode)?,
            Prepare { projections } => turn.prepare(service, &projections, encode)?,
            Resolve {
                stable_id,
                payload_digest,
                confirmed_consumption,
            } => turn.resolve(
                service,
                &MemoryDeliveryReceipt {
                    stable_id,
                    payload_digest,
                    confirmed_consumption,
                },
                encode,
            )?,
            HasExactTools => turn.has_exact_tools(service, encode)?,
            Close => unreachable!("closed before locking the turn"),
        }
    }
}

impl GovernedClient {
    pub fn begin_memory_context(
        &self,
        session: &GovernedClientSession,
        target: GovernedRelTarget,
        conversation: String,
        turn: String,
    ) -> Result<GovernedContextId, ProductError> {
        self.call(&Request::BeginContext {
            token: session.token.to_string(),
            target,
            conversation,
            turn,
        })
    }

    pub fn memory_context(
        &self,
        session: &GovernedClientSession,
        id: GovernedContextId,
        operation: GovernedContextOperation,
    ) -> Result<Value, ProductError> {
        self.call(&Request::Context {
            token: session.token.to_string(),
            id,
            operation,
        })
    }
}
