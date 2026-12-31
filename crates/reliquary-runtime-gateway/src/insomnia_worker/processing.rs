use super::{Instance, OwnerId, SharedEndpoint, now_ns};
use crate::{
    GatewayError, RelInsomniaClaimInput,
    diagnostics::{self, DiagnosticCode, DiagnosticDetail},
};
use reliquary_application::processing_plan::PERSONAL_ATTRIBUTION_REQUIRED;
use reliquary_application::{
    INSOMNIA_EXTRACTOR_CONTRACT_VERSION, NativeInsomniaExtraction,
    commit_prepared_native_import_with_routed_receipts, extract_native_insomnia_with_ownership,
    resolve_import_insomnia_evidence, resolve_native_insomnia_evidence,
};
use reliquary_switchboard::{GeneralEndpoint, GeneralEndpointError, RuntimeEndpointFailure};
use serde_json::Value;
use std::{
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

pub(crate) enum ClaimOutcome {
    Settled,
    Held,
    Deferred,
    ProviderPaused(i64, DiagnosticDetail),
    ProviderBlocked(DiagnosticDetail),
}

#[derive(Clone)]
struct ClaimEndpoint {
    endpoint: SharedEndpoint,
    failure: Arc<Mutex<Option<RuntimeEndpointFailure>>>,
}

impl GeneralEndpoint for ClaimEndpoint {
    fn model(&self) -> &str {
        self.endpoint.model()
    }

    fn complete_json(
        &self,
        prompt: &str,
        input: &str,
        name: &str,
        schema: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        let result = self.endpoint.complete_json(prompt, input, name, schema);
        if let Ok(mut failure) = self.failure.lock() {
            *failure = result.as_ref().err().map(RuntimeEndpointFailure::from);
        }
        result
    }
}

pub(crate) fn process_claim(
    instance: &Instance,
    owner: OwnerId,
    endpoint: &SharedEndpoint,
    phy: Option<OwnerId>,
    mut claim: RelInsomniaClaimInput,
    import_id: Option<&str>,
    ownership: Option<&SharedEndpoint>,
) -> Result<ClaimOutcome, GatewayError> {
    let started = Instant::now();
    let reused_saved_checkpoint = claim.work.held_payload.is_some();
    let operation = if claim.work.retention.is_some() {
        "create_memory"
    } else {
        "insomnia"
    };
    let phy = if claim
        .work
        .retention
        .as_ref()
        .is_some_and(|request| request.phy.is_none())
    {
        None
    } else {
        phy
    };
    let destination = phy.map(OwnerId::as_bytes);
    let hold = |claim: &RelInsomniaClaimInput, reason: &str, payload: Option<Vec<u8>>| {
        if let Some(import_id) = import_id {
            instance.with_rel_writer(owner, |writer| {
                writer.hold_native_import_claim(import_id, claim, now_ns(), reason.into(), payload)
            })??;
        } else {
            instance.hold_insomnia_claim_with_payload(
                owner,
                claim,
                now_ns(),
                reason.into(),
                payload,
            )?;
        }
        diagnostics::report_deferred(
            operation,
            "processing",
            &DiagnosticDetail::new(DiagnosticCode::ProcessingHeld),
            started.elapsed(),
            None,
        );
        Ok(ClaimOutcome::Held)
    };
    let defer = |claim: &RelInsomniaClaimInput, detail: DiagnosticDetail, payload| {
        let seconds = 1u64 << claim.work.attempt_count.saturating_sub(1).min(6);
        let delay = Duration::from_secs(seconds).max(detail.retry_delay().unwrap_or_default());
        let now = now_ns();
        let retry = now.saturating_add(i64::try_from(delay.as_nanos()).unwrap_or(i64::MAX));
        let work = instance.with_rel_writer(owner, |writer| {
            writer.defer_insomnia_claim(
                import_id,
                claim,
                now,
                retry,
                detail.durable_insomnia_reason(),
                payload,
            )
        })??;
        if work.state == reliquary_owner_session::InsomniaWorkState::Held {
            diagnostics::report_deferred(
                operation,
                "processing",
                &DiagnosticDetail::new(DiagnosticCode::ProcessingHeld),
                started.elapsed(),
                None,
            );
            return Ok(if detail.pauses_provider() {
                ClaimOutcome::ProviderPaused(retry, detail)
            } else {
                ClaimOutcome::Held
            });
        }
        diagnostics::report_deferred(
            operation,
            "processing",
            &detail,
            started.elapsed(),
            Some(delay),
        );
        Ok(if detail.pauses_provider() {
            ClaimOutcome::ProviderPaused(retry, detail)
        } else {
            ClaimOutcome::Deferred
        })
    };
    if claim
        .work
        .retention
        .as_ref()
        .is_some_and(|retention| retention.phy != destination)
    {
        return hold(
            &claim,
            "explicit Memory destination changed",
            claim.work.held_payload.clone(),
        );
    }
    let failure = Arc::new(Mutex::new(None));
    let observe = |endpoint: SharedEndpoint| ClaimEndpoint {
        endpoint,
        failure: failure.clone(),
    };
    let extraction = match claim.work.held_payload.as_deref() {
        Some(payload) if import_id.is_some() => {
            NativeInsomniaExtraction::reopen_import_checkpoint(&claim, destination, payload)
        }
        Some(payload) => NativeInsomniaExtraction::reopen_checkpoint(&claim, destination, payload),
        None => extract_native_insomnia_with_ownership(
            observe(endpoint.clone()),
            &claim,
            destination,
            (import_id.is_some() || destination.is_some())
                .then(|| observe(ownership.unwrap_or(endpoint).clone())),
            |requests| {
                if let Some(id) = import_id {
                    instance
                        .with_rel_writer(owner, |writer| {
                            writer
                                .validate_native_import_claim(id, &claim, now_ns())
                                .map_err(|_| {
                                    "import evidence claim is no longer valid".to_owned()
                                })?;
                            resolve_import_insomnia_evidence(
                                writer.read_session(),
                                id,
                                &claim,
                                requests,
                            )
                        })
                        .map_err(|error| error.to_string())?
                } else {
                    instance
                        .with_writable_reliquary(owner, |rel| {
                            resolve_native_insomnia_evidence(rel, &claim, requests)
                        })
                        .map_err(|error| error.to_string())?
                }
            },
        ),
    };
    let extraction = match extraction {
        Ok(value) => value,
        Err(error) if claim.work.held_payload.is_none() => {
            let detail = failure
                .lock()
                .ok()
                .and_then(|failure| *failure)
                .map_or_else(
                    || DiagnosticDetail::new(extraction_diagnostic(validation_reason(&error))),
                    DiagnosticDetail::inference,
                );
            if matches!(
                detail.code(),
                DiagnosticCode::InsomniaExtractionSchema
                    | DiagnosticCode::InsomniaEvidenceValidation
                    | DiagnosticCode::InsomniaExtractionUnclassified
            ) {
                diagnostics::report_insomnia_validation(
                    operation,
                    "extraction",
                    validation_reason(&error),
                    1,
                );
            }

            if detail.is_processing_retry() {
                return defer(&claim, detail, None);
            }
            if detail.blocks_provider() {
                hold(&claim, &detail.durable_insomnia_reason(), None)?;
                return Ok(ClaimOutcome::ProviderBlocked(detail));
            }
            return hold(&claim, detail.summary(), None);
        }
        Err(_) => {
            return hold(
                &claim,
                "Insomnia cannot validate the saved extraction checkpoint",
                claim.work.held_payload.clone(),
            );
        }
    };
    let payload = match extraction.checkpoint(&claim) {
        Ok(payload) => payload,
        Err(_) => return hold(&claim, "Insomnia checkpoint exceeds its bounds", None),
    };
    let model = extraction.model().to_owned();
    let prepared =
        match instance.with_writable_reliquary(owner, |rel| extraction.prepare(rel, &claim)) {
            Ok(Ok(prepared)) => prepared,
            Ok(Err(_)) => return hold(&claim, "Insomnia source validation failed", Some(payload)),
            Err(error) => return Err(error),
        };
    if !prepared.rejected().is_empty() && prepared.candidates().is_empty() {
        let mut counts = std::collections::BTreeMap::new();
        for rejection in prepared.rejected() {
            *counts
                .entry(validation_reason(&rejection.reason))
                .or_insert(0) += 1;
        }
        for (reason, count) in counts {
            diagnostics::report_insomnia_validation(
                operation,
                "all_candidates_rejected",
                reason,
                count,
            );
        }

        if claim.work.held_payload.is_some() {
            return hold(
                &claim,
                "Insomnia saved extraction failed evidence validation",
                claim.work.held_payload.clone(),
            );
        }
        return defer(
            &claim,
            DiagnosticDetail::new(DiagnosticCode::InsomniaEvidenceValidation),
            None,
        );
    }
    let needs_phy = prepared.user_memories().next().is_some();
    if prepared.user_memories().any(|candidate| {
        !claim.turns.iter().any(|turn| {
            turn.node_id == candidate.source_node_id
                && turn.role == "user"
                && turn.principal_id.as_deref() == Some(instance.principal())
        })
    }) {
        return hold(&claim, PERSONAL_ATTRIBUTION_REQUIRED, Some(payload));
    }
    if needs_phy && phy.is_none() {
        return hold(
            &claim,
            "Insomnia requires an authorized PHY destination",
            Some(payload),
        );
    }
    // The exact extraction survives an expired lease or process interruption.
    let checkpoint = match import_id {
        Some(id) => instance
            .with_rel_writer(owner, |writer| {
                writer.checkpoint_native_import_claim(id, &claim, now_ns(), payload.clone())
            })?
            .map_err(GatewayError::from),
        None => instance.checkpoint_insomnia_claim(owner, &claim, now_ns(), payload.clone()),
    };
    claim.work = match checkpoint {
        Ok(work) => work,
        Err(error) => {
            if import_id.is_some()
                && matches!(&error, GatewayError::OwnerSession(error) if error.is_insomnia_lease_expired())
            {
                return defer(
                    &claim,
                    DiagnosticDetail::new(DiagnosticCode::StaleCut),
                    Some(payload),
                );
            }
            if crate::live_status::work_failure(&error).is_processing_retry() {
                return defer(
                    &claim,
                    DiagnosticDetail::new(DiagnosticCode::StaleCut),
                    Some(payload),
                );
            }
            if hold(
                &claim,
                "Insomnia claim expired before publication",
                Some(payload),
            )
            .is_ok()
            {
                return Ok(ClaimOutcome::Held);
            }
            return Err(error);
        }
    };
    let published = publish(
        instance,
        owner,
        phy.filter(|_| needs_phy),
        &claim,
        import_id,
        &prepared,
        &model,
    );
    if let Err(error) = published {
        // Retrying a transient publication must reuse the exact saved proposal.
        let detail = crate::live_status::work_failure(&error);
        if import_id.is_some()
            && matches!(&error, GatewayError::OwnerSession(error) if error.is_insomnia_lease_expired())
        {
            return defer(
                &claim,
                DiagnosticDetail::new(DiagnosticCode::StaleCut),
                claim.work.held_payload.clone(),
            );
        }
        if detail.is_processing_retry() {
            return defer(&claim, detail, claim.work.held_payload.clone());
        }
        if hold(
            &claim,
            "Insomnia publication requires reconciliation",
            claim.work.held_payload.clone(),
        )
        .is_ok()
        {
            return Ok(ClaimOutcome::Held);
        }
        return Err(error);
    }
    if reused_saved_checkpoint {
        diagnostics::report_completed(operation, "saved_checkpoint_reuse", started.elapsed());
    }
    diagnostics::report_completed(operation, "settlement", started.elapsed());
    Ok(ClaimOutcome::Settled)
}

fn publish(
    instance: &Instance,
    owner: OwnerId,
    phy: Option<OwnerId>,
    claim: &RelInsomniaClaimInput,
    import_id: Option<&str>,
    prepared: &reliquary_application::PreparedIngest,
    model: &str,
) -> Result<(), GatewayError> {
    let version = INSOMNIA_EXTRACTOR_CONTRACT_VERSION;
    if let Some(phy) = phy {
        instance.commit_scoped_routed_insomnia_claim(
            owner, phy, claim, prepared, model, version, now_ns, import_id,
        )?;
    } else if let Some(id) = import_id {
        instance.with_rel_writer(owner, |writer| {
            let now = now_ns();
            writer.validate_native_import_claim(id, claim, now)?;
            commit_prepared_native_import_with_routed_receipts(
                writer,
                id,
                prepared,
                &claim.work,
                model,
                version,
                now,
                &[],
            )
            .map_err(|error| GatewayError::RoutedMemory(error.to_string()))
        })??;
    } else {
        instance.commit_prepared_insomnia_claim(
            owner,
            claim,
            prepared,
            model,
            version,
            now_ns(),
        )?;
    }
    Ok(())
}

fn extraction_diagnostic(reason: &str) -> DiagnosticCode {
    match reason {
        "wording_schema" | "ledger_schema" | "ownership_membership" | "model_output_bound" => {
            DiagnosticCode::InsomniaExtractionSchema
        }
        "wording_ledger_mismatch"
        | "ledger_attribution"
        | "source_quote"
        | "attribution_quote"
        | "attribution_incomplete"
        | "attribution_temporal"
        | "attribution_role"
        | "authority_unexpected_provenance"
        | "authority_missing_provenance"
        | "vague_authority"
        | "interrogative_authority"
        | "execution_receipt_framing"
        | "routing_mention_limit"
        | "routing_span_bounds"
        | "routing_span_utf8"
        | "routing_span_text" => DiagnosticCode::InsomniaEvidenceValidation,
        _ => DiagnosticCode::InsomniaExtractionUnclassified,
    }
}

fn validation_reason(error: &str) -> &'static str {
    match error {
        "wording response does not match candidate schema" => "wording_schema",
        "ledger requires turns object"
        | "missing ledger turns object"
        | "ledger must account for every user turn and no other turn"
        | "ledger turn clauses must be an array"
        | "ledger clause count out of range"
        | "ledger clause-field repair remained incomplete"
        | "ledger has too many incomplete clauses to repair"
        | "missing base ledger turns"
        | "turn repair is missing turns object"
        | "clause-field repair is missing repairs object"
        | "clause-field repair count mismatch"
        | "ledger omitted evidence_requests" => "ledger_schema",
        "ledger authority kind and assistant provenance conflict" => {
            "authority_unexpected_provenance"
        }
        "wording response differs from retained ledger clauses" => "wording_ledger_mismatch",
        "ledger attribution is outside the user turn's eligible evidence" => "ledger_attribution",
        "model input exceeds bounded JSON limit" | "ownership input exceeds bounded JSON limit" => {
            "model_input_bound"
        }
        "model response exceeds bounded JSON limit" => "model_output_bound",
        "ownership group count mismatch" | "ownership response omits group" => {
            "ownership_membership"
        }
        "source quote is not verbatim from authority turn" => "source_quote",
        "attribution quote is not in supplied authoritative evidence" => "attribution_quote",
        "source attribution must be complete" => "attribution_incomplete",
        "attribution must not postdate the user authority turn" => "attribution_temporal",
        "authority attribution must identify an assistant turn" => "attribution_role",
        "only adoption or retention may use assistant authority provenance"
        | "direct/correction authority must not use assistant authority provenance" => {
            "authority_unexpected_provenance"
        }
        "adoption authority requires assistant authority provenance"
        | "retention callback requires assistant authority provenance" => {
            "authority_missing_provenance"
        }
        "vague authority turn cannot support detailed memory without authority or grounding provenance" => {
            "vague_authority"
        }
        "interrogative authority does not assert the extracted proposition" => {
            "interrogative_authority"
        }
        "candidate contains execution receipt/progress framing" => "execution_receipt_framing",
        "too many routing mentions" => "routing_mention_limit",
        "routing mention span is out of bounds" => "routing_span_bounds",
        "routing mention splits UTF-8" => "routing_span_utf8",
        "routing mention is not bound to exact candidate text" => "routing_span_text",
        _ => "unclassified",
    }
}

#[cfg(test)]
mod validation_tests {
    use super::*;

    #[test]
    fn validation_details_only_emit_allowlisted_codes() {
        assert_eq!(
            extraction_diagnostic(validation_reason("ledger requires turns object")),
            DiagnosticCode::InsomniaExtractionSchema
        );
        assert_eq!(
            extraction_diagnostic(validation_reason(
                "source quote is not verbatim from authority turn"
            )),
            DiagnosticCode::InsomniaEvidenceValidation
        );
        assert_eq!(
            extraction_diagnostic(validation_reason("unknown private text")),
            DiagnosticCode::InsomniaExtractionUnclassified
        );
        assert_eq!(
            validation_reason("wording response differs from retained ledger clauses"),
            "wording_ledger_mismatch"
        );
        assert_eq!(
            validation_reason("source quote is not verbatim from authority turn"),
            "source_quote"
        );
        for (reason, expected) in [
            ("routing mention splits UTF-8", "routing_span_utf8"),
            (
                "attribution quote is not in supplied authoritative evidence",
                "attribution_quote",
            ),
            (
                "vague authority turn cannot support detailed memory without authority or grounding provenance",
                "vague_authority",
            ),
            (
                "interrogative authority does not assert the extracted proposition",
                "interrogative_authority",
            ),
            (
                "candidate contains execution receipt/progress framing",
                "execution_receipt_framing",
            ),
            (
                "retention callback requires assistant authority provenance",
                "authority_missing_provenance",
            ),
            (
                "routing mention splits UTF-8: private suffix",
                "unclassified",
            ),
        ] {
            assert_eq!(validation_reason(reason), expected);
        }

        assert_eq!(
            validation_reason("private or dynamically constructed error text"),
            "unclassified"
        );
    }
}
