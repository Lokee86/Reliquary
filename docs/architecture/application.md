# Application workflows

Parent index: [Reliquary architecture](./INDEX.md)

## Purpose

Describe the product workflow owner for coordination across semantic services, owner sessions, and external evidence.

## Overview

`reliquary-application` owns named product workflows: conversation and native import publication, memory management, retrieval selection, Dream publication, entity resolution workflows, freshness transitions, vector evaluation/publication coordination, maintenance, history, project correlation, and context preparation. It validates caller and semantic inputs, binds proposals to accepted owner evidence, rechecks staged work, and invokes owner-session operations for durable changes.

Application is the product-policy composition layer. It does not own physical format, store replay, provider transport, principal authentication, or the durable writer handles. Semantic crates can produce bounded proposals or decisions; Application determines whether and how a named product workflow publishes them.

## Workflow and state

Native file import can admit a single turn of up to 256 KiB as its own Episode. Insomnia reads that complete turn for extraction, and publication revalidates the exact Archive evidence. Owner Session checks the Episode before leasing work. Supplemental reads and multi-turn Episodes use the 128 KiB evidence bound.

A committed native file Archive receipt may be closed before any semantic
processing, with its exact source activity cut and queued Episode identities
preserved. Multiple deferred receipts remain inspectable; admit processing
in Archive order. Historical Freshness uses the original closed cut instead
of the physical owner turn counter after other batches were staged. The next
batch starts from the prior settled projection and excludes journal events
already represented there. This is separate from full import completion.

Publication resolves candidate source turns from the accepted Episode itself. It does not reread primary sources through the smaller supplemental turn budget. Supplemental evidence keeps its existing 128 KiB bound.

A typical workflow reads a current owner snapshot, prepares bounded work, validates source identity and provenance, and then commits through an owner-session writer. For instance, native ingest binds extracted candidates to an accepted Archive episode and its turns, checks evidence bounds and identity, and routes candidates by ownership. Publication revalidates the accepted source before committing through owner-session. Retrieval returns selected evidence to the caller. Delivery or Memory mutation requires its own workflow.

PHY Ego captures the accepted audit references, changed source bodies and reopened support for affected paragraphs through the mounted PHY's settled evidence reader. It sends structured draft and verification requests outside the owner lease. When the evidence exceeds the route budget, Application analyzes bounded packets and carries exact source excerpts and verified findings into the final request. A fitting draft bypasses the local tokenizer continuation. The workflow returns a revision-bound publication proposal only after the whole replacement verifies. Under the final writer lease, it checks the prior summary revision, exact source evidence and affected source standing. Unrelated Memory changes can proceed to a later cut. [PHY preparation](../../crates/reliquary-application/src/ego_phy.rs) · [Scripted workflow tests](../../crates/reliquary-application/src/ego_phy_tests.rs)

Live copied-source admission fixes the PHY in the Archive receipt and the verified speaker on the exact turn. Insomnia receives the accepted principal with its episode and evidence and runs the existing ownership classifier. It holds personal proposals when their source turn lacks the authenticated worker principal. The routed workflow reuses its original extraction checkpoint, Memory identity and REL completion receipt when recovering a PHY publication. Postprocessing uses the existing owner-local first Dream pass to make the admitted PHY Memories eligible for ordinary recall.

The service uses the copied source's existing namespace derivation to match a resumed processing request to its accepted host principal. The native worker then uses its current configured routes and the original receipt destination. [Governed copied-source processing](governance.md#copied-source-processing)

Copied Hermes imports validate the ordered Archive source and the host-redacted Echo together. A nonempty Echo projection participates in the copy digest. Under the mounted writer lock, the workflow publishes Archive turns, syncs each source-keyed Echo event, and then commits the checked receipt. An interrupted epoch accepts the same snapshot and sequences on retry. Exact reads require an accepted receipt and can walk a bounded Archive ancestry range across copied suffixes. Governed search builds a bounded copied excerpt from the matched fragment's eligible Archive text after checking that each turn maps to the same copied profile and session for the caller's source principal.

ChatGPT file imports likewise validate the source graph before staging separate
Echo evidence. The source adapter attaches only structured exported summaries,
recaps, and explicit numeric usage counters, and reports missing or unsupported
evidence rather than fabricating it. A retry of identical source bytes uses
the same native epoch and receipt; after a legacy text-only receipt, exact
source and sequence validation permits missing Echo recovery without reopening
semantic processing. Archive turns alone form Episodes and vector input. [Native import API](../public-product-api.md#native-and-copied-source-import-contracts)

[Conversation moves](../public-product-api.md#conversation-moves) retain the profile, session ID and principal-derived namespace of the admitted copy. Application derives the same conversation ID at both owners. A moved head can extend only the current branch at its active destination. Return appends a new generation with the surviving prefix. Resume indicated work through the existing live stages after publishing the new binding. An interrupted import keeps its request ID and its eligible extraction checkpoint. Claims that lose supporting passages enter review before recall can use them again. A move during a Dream pass retires the source import’s pool. Rebuild unfinished comparisons against the destination’s own graph. Use the current Archive removal cut for source and Echo reads. Mounted inspection reports the header version bound by the owner session, including a 2.1 to 2.2 switch during the same mount.

Committed delete and rewind use the mounted writer's copied-source publication. The source scope carries the authorized profile, session and principal. Archive range and Echo projections honor the current source removal cut, including for previously issued references and indexed passages. Observation preparation and review check eligible provenance before sending evidence to the decision endpoint.

Archive hybrid ranking gets lexical match counts from the captured generation's inverted index, whether loaded from a sealed REL frame or rebuilt from source. It combines their scores with exact cosine across that generation before selecting the top results. It returns both score components and the fragment's source range. Application ranks readable Memories and verified current Observation claims in the same owner population. The agentic decision tool evaluates either kind through the same candidate offer. Claim document embeddings use the accepted Memory profile and remain bound to their exact Observation citations. Default semantic ranking checks all available vectors for the bound compatibility profile. Community routing can be selected explicitly by workflows that want a narrowed candidate set.

For temporal requests, Application applies the source-time or Chronos predicate to the captured population before ranking or offering candidates. The shared adapter verifies stored body-bound interpretations for Dream and search. Archive ranking uses eligible turn text for partial fragments because the packed vector spans the full fragment.

Cross-owner workflows keep each mutable authority local. When an operation affects REL and PHY, it uses explicit receipts, copy/reopen verification, or reconciliation rather than exposing a shared store. Retry behavior uses stable request/owner identities and current cuts; stale preparations are rejected or recomputed instead of applied over newer state.

Live processing and native import use the same semantic order. Entity Extraction reads final accepted Memory bodies and saves the exact mention spans before vectors and Dream. Entity Resolution follows settled Dream and uses the owner-local Memory graph as evidence. An explicit native Entity Resolution target leaves an open source epoch staged. Full processing uses the saved spans and accepted decisions when it completes later. The native Dream projection reads accepted source IDs, the durable first-pass settlement ledger and the current import-bound fixed capture. Source settlement counts are distinct from pair decisions; retired or otherwise ineligible sources are excluded, not counted as pending. The same admission predicate drives evaluation and progress.

Application folds a page's nominations into canonical Dream pairs and prepares the captured evidence for classification and verification. It reuses the saved outcome of either step on reopen, drops ineligible pending pairs, and applies checked decisions in stable source order. The owner writer commits the graph groups and first-cycle proofs. [Fixed-pool workflow](../../crates/reliquary-application/src/dream_fixed_pool.rs) · [Save and resume](owner-session.md#fixed-pool-dream-recovery)

Automatic Dream retries an uncertain or invalid model decision for its individual pair. After three attempts, a pair with insufficient evidence settles as a no-link outcome. Lifecycle arbitration retains compatible decisions in pinned candidate order. The evaluated pair outcomes and validated effects publish together before the next Memory advances. Explicit draft publication still requires the caller to resolve its pending pairs.

First-cycle Dream filters Freshness credits to eligible Memories and caps each settlement at 64 recipients. Direct credit roots take precedence. The remaining recipients are ordered by credit amount, with Memory ID breaking ties.

Dream maintenance computes due work with Chronos, prepares the ordinary ranked shortlist with one exact-reference slot, and publishes under the existing active revision fences. The draft withholds incidental new links to Memories archived by the same batch. [Application workflow](../../crates/reliquary-application/src/live_processing/dream_maintenance.rs)

Historical Freshness scores the accepted Archive turns through the import cut. The source Episode and retained evidence determine when imported Memories become available for scoring. Application uses the same scorer for new imports and for correcting a completed import at its original owner cut. The correction uses the accepted Dream settlements and requires no inference.

Inspection projects a Memory summary for one ID at an exact owner cut. It shares the paginated list's lifecycle, canonical status, and Community projection.

Inspection selects the retained revision metadata before loading its payload. Application propagates a failed leased Memory or Archive read as a verification error. A recorded tombstone or pruned body retains its typed availability.

Current Memory detail includes the owner-projected Freshness score when available. The score applies to an admitted, unarchived REL Memory. Historical revision inspection continues to project the selected revision and its retained lifecycle.

Community recompute solves the captured graph and calculates coverage and modularity. Preview returns the report. Apply sends that same partition and its captured versions to the REL writer.

For cross-REL Entity identity, Application exposes the Entity resolver’s owner-local key index to Gateway for paged candidate lookup. Gateway supplies one authorized owner pair at a time. Application prepares and evaluates one pair-specific judgment from the bounded evidence supplied by Gateway. Missing independent evidence settles the pair as unresolved. When both sides can support a judgment, Application invokes the Entity resolver and turns its checked answer into a receipt for the recording REL. During inspection, Application follows each citation to the corresponding owner's retained evidence. A mention citation recovers its exact Memory excerpt after checking the resolved Entity, mention revision or migrated source ordinal, and Memory body. A Relationship citation recovers the grounded quote from its cited Memory.

Application captures audit work from one REL or the active PHY. It rechecks Fresh REL or settled PHY Memory references for Ego topics and hydrates selected sources and resolved Entities for Perception Synthesize. Both owners use the same typed claim, receptor preparation, evidence back-check, native Verify and batched Contribution stages. Pending heads supply the typed prior claim when resynthesizing. Accepted drafts and progress go through the applicable owner-session Observation writer. [Audit work](../../crates/reliquary-application/src/perception_workflow.rs) · [Draft and review](../../crates/reliquary-application/src/observation_drafts.rs)

Application resolves graph slots through the scoped owner at the captured cut. PHY capture plans bounded batches for the due lists and resumes oversized source fields at their exact UTF-8 byte offsets. The PHY evidence reader returns exact text with the accepted revision's source time and temporal metadata for later stages. PHY Perception uses locally settled evidence and records comparison outcomes and review triggers. REL Contribution can also award Freshness credit. [PHY capture](../../crates/reliquary-application/src/perception_workflow/phy_discovery.rs) · [Contribution](../../crates/reliquary-application/src/perception_workflow/contribution.rs)

REL Ego preparation projects Fresh discovery sources and retained predecessor passages through the mounted REL, then uses the captured values outside owner locks. It accepts the complete sealed batch set and compares exact Memory coverage with the destination PHY's saved topics. Configured General synthesis and verification produce point changes with expected revisions. Compatible embedding and validated structured stage results are saved in the protected pending-work database against the sealed run and exact request binding. A retry reuses those results, and clearing the completed run removes its stage rows. REL verification retains only fixed rejection categories and a four-attempt budget under the exact sealed run and request fingerprint. A held verification makes no further inference request after reopening. Explicit retry clears the exhausted counter for the authorized ready run, not accepted stages; completing or discarding a run retires its failure receipts. The mounted publisher rechecks source standing and grants before committing the proposal and completion together. [REL preparation](../../crates/reliquary-application/src/ego_rel_workflow.rs)

Context preparation prepends attributed dependency-synthesis messages before the primary request and counts them under its existing source and compaction budgets. The transcript and source view used for checkpointing contain the existing conversation evidence.

The Context Agent uses the Memory Context structured endpoint for investigation, evidence declaration and the final sourced package. General serves those calls when Memory Context is unset. An investigation begins with the revalidated earlier evidence available to the turn. Earlier package claims keep their original positions when all their cited sources can be reopened. The agent treats these claims as proposals and verifies, revises or extends them using the source evidence. With an empty evidence set, the agent must invoke a Memory or Archive search with a nonempty query before it can declare evidence or report gaps. The agent invokes existing read-only lookups through an authorized adapter and sees when a real search added no evidence. The Memory Retrieval decision endpoint filters Memory candidates. [Context investigation](../../crates/reliquary-application/src/memory_context.rs)

An investigation step can request multiple independent lookups. The agent receives a result for each lookup before choosing its next step, and duplicate requests reuse the existing evidence. Agentic traversal follows links relevant to the active search from a disclosed, revalidated Memory. Exact graph neighbor inspection uses a disclosed Memory reference, lists incoming and outgoing Supersedes relations first, and marks archived neighbors as historical. Only admitted current Memories are eligible for declaration through this graph inspection. [Scoped lookup adapter](../../src/retrieval/memory_context/evidence.rs)

Before declaring, the Context Agent checks which material parts of the question the evidence supports. When the agent marks the question as depending on a current value, plan, or status, declaration requires a scoped Archive search attempt for a later first-hand report or correction. It keeps materially different versions and scopes distinct. It uses a message timestamp as an event date only when the evidence links the event to that time. Material gaps recorded at declaration carry into the final package even if the final response omits them.

The Context Agent declares one `evidence` list of exact references. Core validates those references against the inspected lookup results and uses their stored kinds when checking the final citations. The final package cites declared Memories and inspected Archive and Observation evidence in `claims[].references`. An unopened Archive reference can be offered as a follow-up. Its content must reach the investigation before a claim can cite it. An investigation that found no usable evidence can finish with its gaps even if the model attempted an uncited claim. Free text in the optional follow-up list is discarded without rejecting otherwise valid claims or gaps.

Copied-source preparation binds explicit retention to the verified completed user message. The plan ends that Episode at the user node and sends later rows to the next normal Episode. The import key freezes that split and the request binding with the accepted snapshot. The same Insomnia ledger and bounded evidence retrieval handle the requested proposition. [Explicit Memory API](../public-product-api.md#explicit-memory-requests)

## Failure, recovery, and invariants

Entity failure propagation preserves whether the actual rejected evaluation used the General or Decision route; the same accepted mention and vector bindings govern explicit resume. Decoding and publication remain distinct and no rejection is converted into a successful resolution.


The key invariants are: no semantic output is treated as truth without validation; source evidence must match the owner’s accepted records; mutation is explicit and owner-local; bounded inputs are rejected before expensive reads or provider work where possible; and durable publication goes through a typed owner-session method. Recovery is performed by rereading/replaying owner state and retrying the same stable workflow identity, not by rewriting store files in Application.

Audit discovery and draft preparation retain a content-free provider failure through Application. Observation draft failures identify synthesis, receptor generation, embedding or verification from the relevant stage. Gateway uses these facts when the existing scheduler defers a page. Memory Context investigations enforce bounded iteration, per-step lookup, and serialized prompt-size limits; agentic traversal bounds concurrent anchor evaluation with a fixed worker pool; rewrite closure expansion runs in linear BFS/worklist order; and fixed-pool Dream slot guards recover cleanly from poisoned mutexes. [Observation draft workflow](../../crates/reliquary-application/src/observation_drafts.rs)

A held PHY Ego synthesis or verification stage is represented by a null receipt. Reopening a sealed same-owner source cut retries that exact pending stage rather than replaying a permanent idle result. Accepted batches and non-null receipts remain bound to the original cut.

External Memory preparation opts into bounded wording repair when any candidate is rejected, using the same previously accepted ledger. A verbatim but repeated quote triggers that same repair to obtain a unique contiguous range. The batch must still be entirely valid and each quote uniquely bound to the hydrated host evidence before a proposal can be returned.

Entity evaluation may run on bounded owner-specific snapshots concurrently. Proposals are invalidated and recomputed when newly committed candidate evidence changes their source cut, and a recommendation to create a new Entity is never interpreted as proof of identity. The coordinator preserves the existing validation on every publication.

Application prepares Archive vectors using the whole-turn policy bound into the accepted profile, independently from the Memory-vector dispatch transformation. A changed profile or incompatible redaction semantics is a compatibility error, not a reason to weaken publication checks or alter stored evidence.

## Code map and protecting tests

- Workflow composition and validation: [`crates/reliquary-application/src/lib.rs`](../../crates/reliquary-application/src/lib.rs).
- Workflow modules include [`conversation_workflow.rs`](../../crates/reliquary-application/src/conversation_workflow.rs), [`ingest_publication.rs`](../../crates/reliquary-application/src/ingest_publication.rs), [`dream_publication.rs`](../../crates/reliquary-application/src/dream_publication.rs), [`management_workflow.rs`](../../crates/reliquary-application/src/management_workflow.rs), [`verified_copy_workflow.rs`](../../crates/reliquary-application/src/verified_copy_workflow.rs), and [`context_workflow.rs`](../../crates/reliquary-application/src/context_workflow.rs).
- Unit tests in `lib.rs` include forged-source rejection, bounded evidence checks, owner-lease idempotency, and reopen recovery. Workflow-local tests cover stale Dream preparation, project-source validation, entity reopen/retry, and copy divergence. Native import publication and source replay fixtures open new RELs through the current owner-session initializer. The native import publication fixture verifies that sibling Memories from one extraction share a historical Dream population on full owner replay.
- Public facade and external consumer contract are rooted at [`src/lib.rs`](../../src/lib.rs) and the external integration suite under [`tests/external-consumer`](../../tests/external-consumer).

## Extension seams

Put an operation here when it coordinates distinct owners, translates semantic results into named product policy, or needs to validate provenance across a workflow. Put a single-store replay invariant in that store or owner-session; put provider routing in Switchboard; put host authorization and process lifecycle in Gateway.



A standalone user-origin Memory uses the selected REL or PHY cut and the principal's stable request ID. A replay reuses the timestamp from the accepted revision so the writer can compare the original draft after reopening.

## Dream result compatibility

[Fixed-pool preparation](../../crates/reliquary-application/src/dream_fixed_pool.rs) applies source and nomination limits when creating a capture. Optional digests in [evaluation evidence](../../crates/reliquary-application/src/dream_fixed_pool/evaluation.rs) distinguish changes to classifier and verifier semantics. A pending verifier may change independently. A different classifier or an already attempted incompatible verification returns `IncompleteFrontier`. The existing owner record carries opaque evidence. Default bindings omit the new fields.

## Related docs

- [Reliquary source and binary distribution terms](../../README.md#license)
- [Owner sessions](owner-session.md)
- [Semantic processing](semantic-processing.md)
- [Gateway and host lifecycle](gateway.md)
- [Storage and durable state](storage.md)

## Notes

This page describes shared workflow ownership; individual user and operator procedures belong to their guide/reference owners.

The native Insomnia work projection retains the maximum active provider cooldown separately from the earliest runnable Episode, using only allowlisted persisted diagnostic codes and retry deadlines. The Root lifecycle consumes this projection on a cold restart rather than reopening the throttled route prematurely.

## Foreground cohort versus physical completion

Native import postprocessing validates the exact source-mapped, terminal accepted grouped Insomnia work. A bounded first-round barrier permits eligible accepted Memories to proceed through Entity Extraction, vector publication, Dream and Entity Resolution even when other Episodes are held or deferred; this does not weaken grouped owner or routed PHY evidence. Full native settlement still requires every imported Episode. The original historical Freshness cut is never assigned to an incomplete cohort. Late semantic work uses the current processing cut and preserves original source-time provenance; historical rescoring is rejected for that path. The strict FIFO alternative is the archive-stage-close contract, which remains available when full chronological replay is necessary.

**Boundary of this foreground contract.** It isolates initial Insomnia work-item failures and continues accepted siblings through the requested stages; it does not declare a graph-dependent stage satisfied when its own accepted input fails. Entity extraction retains successfully committed routing metadata but stops admission of further batches on an error. Vector publication retains earlier durable mappings; a batch failure stops that stage and must not silently substitute a different profile. Dream's fixed capture and Entity Resolution's ordered canonical publication prefix are shared semantic dependencies; they cannot be skipped merely because another model reply is available. Fine-grained downstream continuation requires durable exception keys for owner, source import, body/revision and mention or capture, bounded per-key retries, verified independent candidate/write sets, and revalidation against the actual owner cut. Until that is implemented, these cases are explicitly held/deferred/failed, not reported complete. A genuine route refusal, ownership or uncertain writer failure remains a hard fence.
