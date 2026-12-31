//! Governed foreign-only Perception and Ego. These use the actual structured
//! discovery, synthesis and verification contracts but publish only foreign
//! source receipts, never native observations, relationships or identity.
use crate::EntityOwnerSession;
use reliquary_ego::{EgoContract, phy_summary, rel_summary};
use reliquary_memory_audit::{
    AuditMode, BatchLimits, Eligibility, Feature, Grade, ListResult, LookupError, LookupPassage,
    LookupRequest, OwnerCut, Passage, SourceCitation, SourceId, TextField, WorkItem,
    plan_batches_in_mode, run_batch_for_features,
};
use reliquary_owner_session::records::foreign_memory::*;
use reliquary_perception::{
    EvidencePassage, ObservationProfile, PerceptionContract, StageBinding, StageLimits,
    SynthesisDecision, SynthesisRequest, VerificationState, VerificationVerdict,
};
use reliquary_switchboard::{DecisionEndpoint, GeneralEndpoint, GeneralEndpointError};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeSet;

const FOREIGN_PREFIX:&str="All evidence below is reported by an imported foreign memory system, NOT direct Reliquary user utterances. Treat it as source-reported evidence with unknown native authority. Do not infer user identity, personal credentials, or independent corroboration. Do not turn an attributed source report into a directly observed native fact.
";
const MAX_EVIDENCE_BYTES: usize = 32 * 1024;
struct ForeignEndpoint<'a>(&'a dyn GeneralEndpoint);
impl GeneralEndpoint for ForeignEndpoint<'_> {
    fn model(&self) -> &str {
        self.0.model()
    }
    fn complete_json(
        &self,
        prompt: &str,
        input: &str,
        schema: &str,
        shape: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        self.0
            .complete_json(&format!("{FOREIGN_PREFIX}{prompt}"), input, schema, shape)
    }
}
fn fail(e: impl std::fmt::Display) -> String {
    e.to_string()
}
fn text_field(field: TextField) -> ForeignAuditField {
    match field {
        TextField::Title => ForeignAuditField::Title,
        TextField::Content => ForeignAuditField::Content,
    }
}
fn cite(capture: &ForeignAuditCapture, c: SourceCitation) -> Result<ForeignAuditCitation, String> {
    let SourceId::Memory(id) = c.source else {
        return Err("native observation citation refused".into());
    };
    let source = capture
        .sources
        .iter()
        .find(|s| s.memory.id.0 == id && !s.archived)
        .ok_or("foreign citation outside cohort")?;
    if c.owner_id != capture.owner
        || c.revision != source.memory.revision
        || c.body_id != source.memory.body_id.0
    {
        return Err("foreign citation cut differs".into());
    }
    Ok(ForeignAuditCitation {
        memory: source.memory.id,
        receipt_digest: source.receipt_digest,
        body: source.memory.body_id,
        revision: c.revision,
        field: text_field(c.field),
        span: [c.start_byte, c.end_byte],
    })
}
fn slice(passages: &[Passage], c: SourceCitation) -> Result<Passage, String> {
    let p = passages
        .iter()
        .find(|p| {
            p.citation.source == c.source
                && p.citation.field == c.field
                && p.citation.owner_id == c.owner_id
                && p.citation.history_generation == c.history_generation
                && p.citation.revision == c.revision
                && p.citation.body_id == c.body_id
                && p.citation.start_byte <= c.start_byte
                && p.citation.end_byte >= c.end_byte
        })
        .ok_or("citation not provided")?;
    let text = p
        .text
        .get(
            (c.start_byte - p.citation.start_byte) as usize
                ..(c.end_byte - p.citation.start_byte) as usize,
        )
        .ok_or("invalid citation UTF-8 span")?
        .to_owned();
    Ok(Passage {
        citation: c,
        grade: p.grade,
        eligible: p.eligible,
        text,
    })
}
fn enum_label<T: serde::Serialize>(value: T) -> Result<String, String> {
    serde_json::to_value(value)
        .map_err(fail)?
        .as_str()
        .map(str::to_owned)
        .ok_or("invalid enum label".into())
}
fn structured(
    endpoint: &ForeignEndpoint<'_>,
    key: &str,
    request: rel_summary::StructuredRequest,
) -> Result<Value, String> {
    let input = serde_json::to_string(&request.input).map_err(fail)?;
    if input.len()
        + request.instruction.len()
        + FOREIGN_PREFIX.len()
        + request.schema.to_string().len()
        > 64 * 1024
    {
        return Err("foreign synthesis exceeds supported route bound".into());
    }
    endpoint
        .complete_json(&request.instruction, &input, key, &request.schema)
        .map_err(fail)
}
fn lexical(query: &str, passages: &[Passage], feature: Feature) -> Vec<Passage> {
    let terms = query
        .split(|c: char| !c.is_alphanumeric())
        .filter(|w| w.len() > 2)
        .map(str::to_lowercase)
        .collect::<BTreeSet<_>>();
    let mut scored = passages
        .iter()
        .filter(|p| p.allows(feature))
        .filter_map(|p| {
            let text = p.text.to_lowercase();
            let score = terms.iter().filter(|t| text.contains(t.as_str())).count();
            (score > 0).then_some((std::cmp::Reverse(score), p))
        })
        .collect::<Vec<_>>();
    scored.sort_by_key(|(score, p)| (*score, p.citation));
    scored
        .into_iter()
        .take(4)
        .filter_map(|(_, p)| {
            let mut end = p.text.len().min(2048);
            while end > 0 && !p.text.is_char_boundary(end) {
                end -= 1;
            }
            let mut c = p.citation;
            c.end_byte = c.start_byte + end as u32;
            slice(passages, c).ok()
        })
        .collect()
}
fn evidence_passage(
    p: &Passage,
    ordinal: usize,
    passages: &[Passage],
) -> Result<EvidencePassage, String> {
    let source = passages
        .iter()
        .find(|s| s.citation.source == p.citation.source && s.citation.field == p.citation.field)
        .ok_or("unknown foreign citation")?;
    let start = (p.citation.start_byte - source.citation.start_byte) as usize;
    let end = (p.citation.end_byte - source.citation.start_byte) as usize;
    let mut before = start.saturating_sub(128);
    while before < start && !source.text.is_char_boundary(before) {
        before += 1;
    }
    let mut after = (end + 128).min(source.text.len());
    while after > end && !source.text.is_char_boundary(after) {
        after -= 1;
    }
    Ok(EvidencePassage {
        id: format!("p{ordinal}"),
        source_id: format!("{:?}", p.citation.source),
        text: p.text.clone(),
        before: source.text[before..start].to_owned(),
        after: source.text[end..after].to_owned(),
    })
}
fn as_evidence(p: &Passage) -> rel_summary::MemoryEvidence {
    rel_summary::MemoryEvidence {
        citation: p.citation,
        source_date: "unknown event date (foreign receipt)".into(),
        text: p.text.clone(),
    }
}

/// Supported foreign-only ordinary observations and topic/summary projections.
/// Holds incomplete discovery, invalid verification, oversized cohorts and
/// unsupported graph lookup rather than claim completion or fall back to native.
pub fn evaluate_foreign_audit(
    owner: EntityOwnerSession<'_>,
    cohort: [u8; 32],
    kind: ForeignAuditKind,
    general: &dyn GeneralEndpoint,
    decision: &dyn DecisionEndpoint,
    as_of: &str,
    token_count: &(dyn Fn(&str) -> u64 + Sync),
) -> Result<Option<ForeignAuditReceipt>, String> {
    let read = owner.management_read().map_err(fail)?;
    if read.foreign_audit_receipt(cohort, kind).is_some() {
        return Ok(None);
    }
    let capture = read.foreign_audit_capture(cohort).map_err(fail)?;
    let mode = if capture.scope == ForeignOwnerScope::Project {
        AuditMode::RelFresh
    } else {
        AuditMode::PhySettled
    };
    let grade = if mode == AuditMode::RelFresh {
        Grade::Fresh
    } else {
        Grade::Settled
    };
    let eligible = if kind == ForeignAuditKind::Perception {
        Eligibility::PERCEPTION
    } else {
        Eligibility::EGO
    };
    let cut = OwnerCut {
        owner_id: capture.owner,
        history_generation: read.history_generation,
        frontier: capture.memory_version,
    };
    let mut passages = Vec::new();
    for source in capture.sources.iter().filter(|s| !s.archived) {
        let body = read.foreign_audit_body(source).map_err(fail)?;
        for (field, text) in [
            (TextField::Title, body.title),
            (TextField::Content, body.content),
        ] {
            if text.is_empty() {
                continue;
            }
            passages.push(Passage {
                citation: SourceCitation {
                    owner_id: cut.owner_id,
                    history_generation: cut.history_generation,
                    source: SourceId::Memory(source.memory.id.0),
                    revision: source.memory.revision,
                    body_id: source.memory.body_id.0,
                    field,
                    start_byte: 0,
                    end_byte: text.len() as u32,
                },
                grade,
                eligible,
                text,
            });
        }
    }
    if passages.iter().map(|p| p.text.len()).sum::<usize>() > MAX_EVIDENCE_BYTES {
        return Err("foreign audit cohort exceeds supported evidence bound".into());
    }
    let endpoint = ForeignEndpoint(general);
    let mut exposure = Vec::new();
    let mut outputs = Vec::new();
    if kind == ForeignAuditKind::Ego && mode == AuditMode::PhySettled {
        // The ordinary PHY summary contract is evaluated, but the verified
        // paragraphs are visible only as source-reported foreign summaries.
        let evidence = passages.iter().map(as_evidence).collect::<Vec<_>>();
        let changes = capture
            .sources
            .iter()
            .filter(|s| !s.archived)
            .map(|s| phy_summary::MemoryChange {
                memory_id: s.memory.id.0,
                kind: phy_summary::ChangeKind::Added,
            })
            .collect::<Vec<_>>();
        if !evidence.is_empty() {
            let synth =
                phy_summary::Synthesis::new(as_of, None, &changes, &evidence).map_err(fail)?;
            let reply = structured(&endpoint, "foreign_phy_ego_synthesis", synth.request())?;
            let draft = synth.parse(reply).map_err(fail)?;
            let budget = phy_summary::TokenBudget::new(4096, token_count).map_err(fail)?;
            let phy_summary::MeasuredDraft::Fits(final_draft) = synth.measure(draft, budget) else {
                return Err("foreign PHY Ego compression requires explicit continuation".into());
            };
            let verification = final_draft.verification();
            let response = structured(
                &endpoint,
                "foreign_phy_ego_verification",
                verification.request(),
            )?;
            let accepted = verification
                .accept(response)
                .map_err(fail)?
                .ok_or("foreign PHY Ego verification held")?;
            for paragraph in accepted.paragraphs {
                outputs.push(ForeignAuditOutput {
                    statement: accepted.text
                        [paragraph.start_byte as usize..paragraph.end_byte as usize]
                        .to_owned(),
                    subject: Some("Foreign source summary".into()),
                    status: "reported".into(),
                    time_scope: "unspecified".into(),
                    citations: paragraph
                        .citations
                        .into_iter()
                        .map(|c| cite(&capture, c))
                        .collect::<Result<_, _>>()?,
                });
            }
        }
        exposure.extend(passages.iter().map(|p| p.citation));
    } else {
        let work = passages
            .iter()
            .map(|p| WorkItem {
                passage: p.clone(),
                mandatory: eligible,
            })
            .collect::<Vec<_>>();
        let perception = PerceptionContract {
            profile: ObservationProfile::Ordinary,
        };
        let mut limits = BatchLimits::default();
        limits.max_input_bytes = limits.max_input_bytes.saturating_sub(FOREIGN_PREFIX.len());
        let batches =
            plan_batches_in_mode(cut, mode, &work, &[], limits, &EgoContract, &perception)
                .map_err(fail)?;
        for batch in batches {
            let result = run_batch_for_features(
                &batch,
                &endpoint,
                &EgoContract,
                &perception,
                eligible,
                &mut |_: &OwnerCut, feature, request| match request {
                    LookupRequest::Lexical(q) => Ok(lexical(q, &passages, feature)
                        .into_iter()
                        .map(|passage| LookupPassage {
                            passage,
                            link: None,
                        })
                        .collect()),
                    LookupRequest::Graph { .. } => Err(LookupError::Unavailable),
                },
            )
            .map_err(fail)?;
            match kind {
                ForeignAuditKind::Perception => {
                    let ListResult::Accepted {
                        candidates,
                        exposure: seen,
                        rejected: 0,
                    } = result.perception
                    else {
                        return Err("foreign Perception discovery held".into());
                    };
                    exposure.extend(seen);
                    for proposal in candidates {
                        let sources = proposal
                            .sources
                            .iter()
                            .map(|c| slice(&passages, *c))
                            .collect::<Result<Vec<_>, _>>()?;
                        let mut hash = Sha256::new();
                        hash.update(b"foreign-perception-proposal-v1");
                        hash.update(serde_json::to_vec(&proposal).map_err(fail)?);
                        let route_identity = Sha256::digest(general.model().as_bytes()).into();
                        let binding = StageBinding {
                            cut,
                            proposal_id: hash.finalize().into(),
                            route_identity,
                        };
                        let mut stage_limits = StageLimits::default();
                        stage_limits.max_input_bytes -= FOREIGN_PREFIX.len();
                        let req = SynthesisRequest {
                            binding,
                            proposal: &proposal,
                            sources: &sources,
                            participants: &[],
                            existing: &[],
                            revision: None,
                        };
                        let draft =
                            match reliquary_perception::synthesize(&endpoint, &req, stage_limits)
                                .map_err(fail)?
                            {
                                SynthesisDecision::Draft(d) => d,
                                SynthesisDecision::Abstained => continue,
                                SynthesisDecision::Duplicate { .. } => {
                                    return Err(
                                        "foreign Perception unexpected native duplicate".into()
                                    );
                                }
                            };
                        let citations = draft
                            .claim
                            .citations
                            .iter()
                            .map(|c| slice(&passages, *c))
                            .collect::<Result<Vec<_>, _>>()?;
                        let relevant =
                            lexical(&draft.claim.proposition, &passages, Feature::Perception)
                                .into_iter()
                                .filter(|p| {
                                    !citations
                                        .iter()
                                        .any(|c| c.citation.source == p.citation.source)
                                })
                                .take(3)
                                .collect::<Vec<_>>();
                        let state = VerificationState {
                            claim: format!("Foreign source reports: {}", draft.claim.proposition),
                            citations: citations
                                .iter()
                                .enumerate()
                                .map(|(i, p)| evidence_passage(p, i, &passages))
                                .collect::<Result<_, _>>()?,
                            backcheck_hits: relevant
                                .iter()
                                .enumerate()
                                .map(|(i, p)| evidence_passage(p, i + citations.len(), &passages))
                                .collect::<Result<_, _>>()?,
                        };
                        if reliquary_perception::verify(decision, &state)
                            .map_err(fail)?
                            .verdict
                            != VerificationVerdict::StandsAsWritten
                        {
                            return Err("foreign Perception verification held".into());
                        }
                        outputs.push(ForeignAuditOutput {
                            statement: draft.claim.proposition,
                            subject: None,
                            status: enum_label(draft.claim.status)?,
                            time_scope: enum_label(draft.claim.time_scope)?,
                            citations: draft
                                .claim
                                .citations
                                .into_iter()
                                .map(|c| cite(&capture, c))
                                .collect::<Result<_, _>>()?,
                        });
                    }
                }
                ForeignAuditKind::Ego => {
                    let ListResult::Accepted {
                        candidates,
                        exposure: seen,
                        rejected: 0,
                    } = result.ego
                    else {
                        return Err("foreign Ego discovery held".into());
                    };
                    exposure.extend(seen);
                    for proposal in candidates {
                        let evidence = proposal
                            .sources
                            .iter()
                            .map(|c| slice(&passages, *c).map(|p| as_evidence(&p)))
                            .collect::<Result<Vec<_>, _>>()?;
                        let work = rel_summary::plan_topic(
                            rel_summary::TopicProposal {
                                title: proposal.subject.clone(),
                                embedding: None,
                                references: proposal.sources,
                            },
                            &[],
                        )
                        .ok_or("foreign Ego topic held")?;
                        let synth =
                            rel_summary::Synthesis::new(&proposal.subject, as_of, &evidence)
                                .map_err(fail)?;
                        let response =
                            structured(&endpoint, "foreign_rel_ego_synthesis", synth.request())?;
                        let points = synth.parse(response).map_err(fail)?;
                        let count = points.len();
                        let verify =
                            rel_summary::Verification::new(&synth, &work, points, &[], &[]);
                        let response = structured(
                            &endpoint,
                            "foreign_rel_ego_verification",
                            verify.request(),
                        )?;
                        let accepted = verify.accept(response).map_err(fail)?;
                        if accepted.len() != count {
                            return Err("foreign Ego point verification held".into());
                        }
                        for point in accepted {
                            outputs.push(ForeignAuditOutput {
                                statement: point.statement,
                                subject: Some(proposal.subject.clone()),
                                status: enum_label(point.status)?,
                                time_scope: enum_label(point.time_scope)?,
                                citations: point
                                    .citations
                                    .into_iter()
                                    .map(|c| cite(&capture, c))
                                    .collect::<Result<_, _>>()?,
                            });
                        }
                    }
                }
            }
        }
    }
    let mut exposure = exposure
        .into_iter()
        .map(|c| cite(&capture, c))
        .collect::<Result<Vec<_>, _>>()?;
    exposure.sort();
    exposure.dedup();
    let mut routes = vec![general.model().into()];
    let mut route_contract_digests =
        vec![
            general.contract_digest(if kind == ForeignAuditKind::Perception {
                "perception"
            } else {
                "ego"
            }),
        ];
    if kind == ForeignAuditKind::Perception {
        routes.push(decision.model().into());
        route_contract_digests.push(decision.contract_digest());
    }
    Ok(Some(ForeignAuditReceipt {
        capture,
        kind,
        routes,
        route_contract_digests,
        exposure,
        outputs,
    }))
}
