# Current planning owner

Parent index: [Planning](./INDEX.md)

## Purpose

Track open work, integration status and the acceptance records for completed plans.

## Overview

The current public contract is owned by [API](../public-product-api.md), [CLI](../reference/cli.md), [configuration](../configured-runtime.md) and [architecture](../architecture/INDEX.md). Historical completion of individual rebuild gates does not establish future capability completeness.

## Active planning

1. **Local performance.** The matched Core, host startup, and recall pass is recorded. The matched 2.0 and 2.1 recheck covers all six owners. The [Ellis storage comparison](../acceptance/storage-footprint-2026-12-13.md) measures persistent bytes with and without HNSW. The historical G5 peak-working-set target remains open. [Matched recheck](../acceptance/g5-owner-open-and-recovery-2026-11-20.md#v024-matched-recheck) · [Windows measurements](../acceptance/local-performance-2026-12-02.md) · [Specification](local-performance-spec-2026-12-01.md)
2. **Live status.** Use the existing diagnostic details and owning workers' state to show what is running, waiting, retrying or failed. Verify a Perception retry before adding broader coverage. [Live status specification](live-status-spec-2026-12-01.md)
3. **Recovery and operator controls.** Scoped pause, resume and exact Episode retry are implemented for Hermes and Mercury. The two host checks and stock Hermes REL/PHY profile restore passed with scripted failures. [Recovery acceptance](live-recovery-and-controls-spec-2026-12-01.md#local-acceptance) · [Operator recovery](../operator-workflow.md#hosted-source-processing-controls)
4. **Governance and multi-user operation.** Shared roles, registered PHY access and live revocation are in Core. Profiles can govern plain or encrypted RELs. Focused acceptance covers concurrent writers, isolated profiles, session admission at capacity and the IPC frame cap. [Storage and governance design](#rel-encryption-and-gateway-governance) [Governance acceptance](../acceptance/governance-acceptance-2026-12-02.md#concurrent-users-and-service-limits)
5. **Packaged Mercury verification.** The unpacked Windows package committed a Memory and returned the same receipt after restart. The standalone CLI verified the exact saved revision. [Package evidence](../acceptance/governance-acceptance-2026-12-02.md#packaged-mercury-write-and-reopen)
6. **Hermes setup and standalone access.** The standalone CLI provides a setup flow and local MCP server. The release workflow builds Windows x86-64, both Linux architectures, and both macOS architectures from one tagged Core revision. [Standalone onboarding specification](standalone-onboarding-spec-2026-12-03.md)
7. **Fixed-pool Dream.** Core uses one durable evaluation and recovery path for imports and normal processing. The synthetic import comparison measures through durable settlement. [Specification](dream-fixed-pool-spec-2026-12-04.md) · [Durable import results](../acceptance/bulk-dream-import-trial-2026-12-04.md#durable-import-benchmark)
8. **Dream maintenance.** Core restores 30-day Chronos cooldowns and uses exact references to find active pairs the first pass missed. [Maintenance specification](dream-maintenance-spec-2026-12-04.md) · [Current behavior](../architecture/semantic-processing.md#dream-maintenance)
9. **Conversation moves between RELs.** [Captured chat moves](../public-product-api.md#conversation-moves) upgrade participating 2.1 RELs to 2.2, transfer staged work and settled evidence, and queue separate extraction for mixed evidence. A return respects rewinds, deletions and local Perception decisions. General historical restoration remains deferred. [Specification and implementation plan](conversation-moves-between-rels-spec-2026-12-11.md)
10. **Runtime configuration and inference contracts.** [Local policy revisions](../configured-runtime.md#runtime-policies) support owner modes, worker limits and contract overrides. Durable cost controls, selective reprocessing and full host parity remain open. [Specification](runtime-configuration-spec-2026-12-13.md) · [Implementation plan](runtime-configuration-plan-2026-12-13.md)
11. **Import inference efficiency.** Measure repeated work in Switchboard, then test [prompt prefix caching and decision models](#prompt-prefix-caching-and-decision-models) against the existing inference contracts.

Inference benchmarking is paused. The matched Space Rocks trial, the December 4 and 5 BEAM 100k runs, and historical LoCoMo and LongMemEval results remain reference evidence. Supporting artifacts are in the [Reliquary benchmark repository](https://github.com/Lokee86/reliquary-benchmarks): [Space Rocks traces](https://github.com/Lokee86/reliquary-benchmarks/tree/main/space-rocks-context-graph-2026-11-28), [BEAM 100k rerun report](https://github.com/Lokee86/reliquary-benchmarks/blob/b3e860ff9620ea49ae3f27c35aced3a93ee1cb1b/beam/RESULTS-100K-2026-12-05.md), [LoCoMo results](https://github.com/Lokee86/reliquary-benchmarks/blob/main/locomo/RESULTS.md), and [LongMemEval artifacts](https://github.com/Lokee86/reliquary-benchmarks/tree/main/longmemeval-v1/artifacts). A future comparison of Freshness effects needs Memories with different scores. Use scripted providers for correctness and failure testing. [Space Rocks benchmark](../acceptance/context-retrieval-benchmark-2026-11-28.md) · [BEAM baseline](../acceptance/beam-100k-2026-12-04.md) · [BEAM rerun](../acceptance/beam-100k-2026-12-05.md)

## Prompt prefix caching and decision models

**Planned.** Reduce repeated inference while preserving each stage's evidence, independent judgments and recovery behavior. Keep current routes authoritative during evaluation.

1. **Measure usage by operation.** Extend [runtime accounting](runtime-configuration-spec-2026-12-13.md#dispatch-and-accounting) with attempts, retries, processing time, input and output by provider and model. Separate Dream classification from verification and Entity resolution from admission. Break input down into cache reads, cache writes and uncached input where reported. Count each token once and mark missing counters unknown. Report gross model tokens per accepted source token alongside cache reuse and embedding usage. Cache hits can reduce computation while the gross ratio stays unchanged.
2. **Test Dream classification first.** The built-in classifier instructions measure about 1,726 tokens with `o200k_base`, compared with 146 for the verifier, excluding schemas and pair data. On supported [Switchboard](../architecture/switchboard.md) routes, compare the current request with the same instructions in an initial developer message. Keep the schema stable and the changing pair evidence last. Confirm cache hits per provider, including Codex. Measure after redaction without logging payloads or stabilizing private aliases. Keep one pair per judgment.
3. **Pilot optional decision models.** Start with Jev. Give each candidate its own opt-in adapter under the existing [operation contracts](../configured-runtime.md#operation-contracts). Apply the same owner permissions, provider filters and validation to every attempt.

| Operation | Decision to test | Fidelity requirements |
|---|---|---|
| Dream verification | Judge relation, direction and evidence separately as yes, no or uncertain. | Keep independent verification for duplicate and supersession proposals. Require three yes answers for approval. Preserve the classifier and its verbatim evidence from both Memories. |
| Insomnia ownership | Choose user or project for each fixed group. | Preserve group IDs, authority, provenance and project ownership for ambiguous cases. Keep ledger extraction and wording separate. |
| Entity resolution | Test the full judgment after the existing fast path. | Validate the decision, candidate index, reason, identity relation and mention kind. Keep new Entity admission and summary generation separate. |
| Insomnia clause repair | Limit the pilot to enumerated fields and eligible IDs. | Retain generative repair whenever a proposition needs wording. |

**Acceptance.** Use scripted providers to exercise all 27 Dream verification combinations, malformed replies, retry limits and [restart from a saved classification](dream-fixed-pool-spec-2026-12-04.md#resume-after-interruption). When benchmarking resumes, compare one change at a time on identical frozen evidence. Review differences in judgments, citations, ownership, graph links, lifecycle changes and Freshness. Require equivalent fidelity and measured improvement before changing defaults. Preserve rollback to the original route.

## REL encryption and gateway governance

REL encryption is optional in Core. Standalone owners can create, copy, open, verify and repair a passphrase-protected REL through the Core API and CLI. A gateway can keep keys in service custody. An owner can move a passphrase-protected REL to another gateway and unlock it there. Both modes use the authenticated container and the same owner-session validation. [REL encryption](../architecture/storage.md#rel-encryption) · [Key custody](../architecture/storage.md#protected-rel-key-custody)

The gateway profile registers each REL by stable owner ID and authorizes operations using membership, roles, scopes and the registered PHY. The service can enroll a plain REL or retain its portable passphrase protection. Direct access to a plain REL depends on filesystem permissions. The destination profile sets its own grants when an owner transfers a portable REL. [Profile policy](../architecture/governance.md#roles-and-scopes) · [Enrollment](../architecture/governance.md#service-admission-and-protected-owners) · [Local verification](../acceptance/governance-acceptance-2026-12-02.md#optional-rel-encryption)

## Parked reasoning work

Cross-owner reasoning is parked. This includes new cross-owner Observations and Relationships, summary synthesis using evidence from multiple owners, and expanding Entity discovery to matches that share only a description. Keep the [cross-owner Relationship decision](https://github.com/Lokee86/Reliquary/blob/a57a823f87399e4c2028dd74987c47cba800067e/docs/decisions/0034-cross-owner-relationship-graph-and-active-phy-privacy.md), the [Ego synthesis boundary](ego-implementation-spec-2026-11-27.md#notes), and the [Entity acceptance evidence](../acceptance/cross-rel-entity-identity-2026-11-23.md) for future reference.

## Current status and planned ownership

Structured errors and logging have been implemented and verified locally in Core, the Hermes plugin and Mercury. [Runtime diagnostics](../operator-workflow.md#read-runtime-diagnostics)

REL 2.1 supports durable dependency declarations, authorized parent resolution and ambient context. New REL creation is scope-free, and Hermes uses authorized mount roles for admission. The implementation preserved existing owner IDs and headers. [Original roadmap](../rel-homogeneity-and-dependency-roadmap-2026-11-10.md) · [Dependency port acceptance](../acceptance/rel-dependency-port-2026-11-18.md) · [Homogeneity acceptance](../acceptance/rel-homogeneity-2026-11-18.md)

The [standards remediation specification](../engineering-standards-remediation-spec-2026-11-10.md) recorded the work for ES01–ES06. [Final local verification](../acceptance/es06-local-verification-2026-11-11.md) records completed local structural, policy, behavioral and independent source-to-document checks. The [v0.2.3 hosted run](https://github.com/Lokee86/Reliquary/actions/runs/46228995862) passed the documentation, architecture, and product jobs. Formal standards adoption is recorded as audit-pending.

Manual community recomputation follows the [Leiden specification](leiden-community-recomputation-spec-2026-11-18.md) and [execution plan](leiden-community-recomputation-plan-2026-11-18.md). The operator runs preview and apply through the existing REL management boundary.

Core discovers Entity pairs across authorized RELs from matching names, aliases and structured identifiers in Memories that mention the endpoints. It records and revisits their judgments, and callers can list pairs by peer or request a specific comparison. Production retains the one-call comparison after the staged three-call trial. The 28-day and Ellis copies produced zero candidates with these signals. The sustained-write cost of rebuilding discovery indexes remains unmeasured on a year-scale REL. [Acceptance and trial results](../acceptance/cross-rel-entity-identity-2026-11-23.md)

Core supports explicit, reversible operator confirmation for a selected cross-REL pair. Enabling the action in Hermes requires a trusted operator interaction and its own host verification. [Public API](../public-product-api.md#confirm-or-undo-separation)

Core v0.2.3 supports `memory_context_retrieval` and shared confirmed-use Freshness with direct recall. It is the default in Hermes v0.3.5 on supported transports and in Mercury main. [Current API](../public-product-api.md#memory-context-retrieval) · [Hermes release](https://github.com/Lokee86/reliquary-hermes/releases/tag/v0.3.5) · [Mercury integration](https://github.com/itsflownium/mercury-hermes-rust-rewrite/pull/51)

`create_memory` shipped in Hermes v0.3.6 for supported stock Hermes versions starting at v0.23.4. The Hermes catalog update and the native Mercury integration have both merged. The tool still requires a compatible Core reader and trusted completed-turn evidence. [Current API](../public-product-api.md#explicit-memory-requests) · [Hermes v0.3.6](https://github.com/Lokee86/reliquary-hermes/releases/tag/v0.3.6) · [Catalog update](https://github.com/NousResearch/hermes-agent/pull/158131) · [Mercury integration](https://github.com/itsflownium/mercury-hermes-rust-rewrite/pull/52)

Core memory availability hints can name relevant authorized connected RELs. The Context Agent uses its own Memory Context completion slot with General as the fallback. Perception uses the configured General Decision model. Hermes plugin main contains the routing update after v0.3.6. The Mercury routing PR remains open. [Route selection](../configured-runtime.md#route-selection) · [Hermes route update](https://github.com/Lokee86/reliquary-hermes/commit/4acabc7fb5406ce32fa51a1d40cf35d4c2626edd) · [Mercury routing PR](https://github.com/itsflownium/mercury-hermes-rust-rewrite/pull/63)

## Shared Memory Web audit

Ego and Perception use the same audit code for bounded batches, coverage of selected Memories, optional authorized REL search and source references. One structured discovery call returns two lists. Ego receives suggested topics and Fresh Memory references. Perception receives proposed Observations and source references, with resolved Entities for Relationships. [Audit handoff](memory-web-audit-handoff-spec-2026-11-26.md)

The first audit covers the entire eligible initial cut in bounded batches and publishes accepted results along the way. A recurring audit runs after each 25 newly settled Memories and examines the changed sources and affected graph endpoints, with local context as needed. Each discovery request holds up to 125 distinct Memories. Each run adds up to 15 Stale and five Dormant inputs for Perception, with independent rotation. The samples also route to existing Observation receptors. Ego keeps its Fresh-only evidence boundary. [Historical Ego audit plan](https://github.com/Lokee86/Reliquary/blob/2b5bd0eabfbac0a85f899d7d730220b5e8e93efa/docs/ego-service-crate-extraction-spec-2026-10-28.md#L55-L65) · [Shared audit and Observation specification](memory-web-audit-spec-2026-11-24.md) · [Implementation plan](memory-web-audit-plan-2026-11-24.md)

## Ego summary contracts

The [Ego specification and implementation plan](ego-implementation-spec-2026-11-27.md) connects the audit, both summaries, Inspector controls and the shared host package.

The active PHY stores an itemized summary for each eligible source REL. Each section has independently readable points and exact supporting Memory references. The source REL supplies the current Freshness scores for context selection. The PHY stores versioned summary records with exact provenance. [Durable summary records](ego-rel-summary-spec-2026-11-26.md#durable-summary-records)

For the REL-backed summary, Ego consolidates and compares the audit topics before synthesis. It drafts up to five points per topic in one structured call, verifies those exact points and citations in a second structured call, and publishes accepted points with the source cut. [Frozen synthesis and verification contract](ego-rel-summary-spec-2026-11-26.md)

## PHY summary

Ego maintains one current text summary of the active PHY's own Memories. A successful refresh replaces the current text as a whole and records its source cut and provenance. Topics and points can organize the draft. The routine user profile and on-demand recall draw from the same saved summary, and recall can also search the original PHY Memories. [Durable handoff](#ego-audit-handoff-and-recovery)

Every Memory category and type is eligible. The audit reads active, settled PHY Memories and selects durable personal context and standing guidance for the summary. Cover the initial eligible cut, then refresh after five eligible Memory changes. Use the source timestamp to order evidence and Chronos to resolve supported time limits. Apply corrections within their scope and retain narrower rules that still apply. [Audit handoff](memory-web-audit-handoff-spec-2026-11-26.md) · [Temporal evidence](temporal-search-spec-2026-11-23.md)

1. **Audit and synthesize.** The initial pass drafts from the audited PHY evidence. On refresh, start with the previous verified text and its source references, the audited changes since that revision's source cut, and the original Memory passages needed to check affected claims. Carry forward supported material with its provenance. Reopen the evidence for claims affected by a correction, withdrawal or substantive rewrite. Produce a source-backed draft of the full replacement summary.
2. **Check size.** Measure the exact draft text with the token counter used for the saved cap. A draft that fits goes directly to verification.
3. **Compress if over budget.** Give the full draft to one bounded compression job. The model rewrites for information density and can use a tokenizer tool to measure candidate text and refine it within the same job. Preserve as many distinct facts as possible, including dates, scope, conditions and exceptions that change their meaning. Use the same token counter for the tool and the final size check. [Token-counting interface](../../crates/reliquary-context-engine/src/compaction_budget.rs)
4. **Verify the final text and save.** Verify the exact candidate against the captured sources. If compression ran, compare with the draft for material information lost or changed in the rewrite. Recheck the final size and source standing before publishing the whole replacement and its source cut. Publish only after those checks and verification pass. [Ego audit handoff and recovery](#ego-audit-handoff-and-recovery)

Core sets the saved cap to 4,000 tokens. Ego uses the supplied counter and selects the routine profile within the package budget assigned by Context Engine. The verified Hermes and Mercury adapters use UTF-8 bytes as a conservative bound. [Saved summary cap](../../crates/reliquary-ego-store/src/summary.rs#L188) · [Ego host acceptance](../acceptance/ego-host-integration-2026-11-27.md)

## Ego audit handoff and recovery

Ego keeps work in progress in a local SQLite database. Each accepted batch stores topics and exact Memory references under a stable ID bound to the active PHY, source owner and captured cut. The handoff commits before the corresponding Ego audit cursor advances. Reopening can resume from those references.

Ego commits the summary and its source cut to the PHY before clearing the pending rows. Recovery recognizes a committed completion and clears its rows. [Proposal handoff](memory-web-audit-handoff-spec-2026-11-26.md) · [Ego acceptance](../acceptance/ego-host-integration-2026-11-27.md)

## Ego summary inspection and control

Authorized inspection can show current and retained revisions and their provenance under the existing PHY and source access rules. Manual changes append revisions, and removals append tombstones. A point replacement keeps the same point ID. For a summary with sections and points, a topic tombstone takes the topic and its points out of the current summary. Inspection leaves Freshness unchanged.

By default, a later audit can propose an equivalent topic or point and publish a new entry when its sources support it. Opt-in suppression sets a flag on the item's tombstone. Future comparisons use the retained text, scope and vector. Lifting suppression appends a change to the flag. [Topic and point suppression](ego-rel-summary-spec-2026-11-26.md#topic-and-point-suppression)

For Freshness, a REL-backed point stays eligible while its average source score is Fresh. Under budget pressure, remove the points with the most Stale or Dormant supporting Memories first. See the [REL point selection rule](ego-implementation-spec-2026-11-27.md#shared-budget-and-host-assembly) for tie-breaks. Freshness eligibility changes feed the next scheduled audit, and context assembly uses current scores. The scheduled audit supersedes the proposed standalone Freshness trigger. [Audit cadence](memory-web-audit-spec-2026-11-24.md#automatic-audit-cadence-and-sampling)

## Ego Identity

Identity holds the assistant's user-authored role, voice and standing self-description as a named record in the active PHY. The Inspector lets authorized users create and edit Identities, see which one is active, and explicitly switch to another saved Identity. Edits append a revision. Switching is a separate selection of the active Identity. [Current Identity storage](../../crates/reliquary-ego-store/src/store.rs) · [Earlier activation API](https://github.com/Lokee86/Reliquary/blob/973617b2/src/phylactery_ego.rs#L40-L62)

The [single PHY summary](#phy-summary) carries learned preferences about how to work with the user. Together, Identity and that summary supersede the earlier standalone Personality layer.

The user invokes `/identity` to have the assistant draft a change to a selected Identity. Show the exact proposed text and save it only after the user approves it. Bind that approval to the target PHY, Identity ID, expected revision and approved text. Recheck write access and the revision at save time. A user's direct edits in the Inspector use the same owner and revision checks.

## Ego Anchors

Show Anchors as **Pinned context** in the Inspector. Authorized users can view, create, edit and remove pins directly. Show each pin's owner and editable priority. New Pins default to Normal. A PHY pin carries user-specific standing context. A REL pin carries standing context for work in that REL. A private preference about one REL can stay PHY-owned with its applicability stated in the text. Ego selects applicable authorized pins for its budgeted package. [Existing Anchor storage](../../crates/reliquary-ego-store/src/store.rs)

Rank applicable, authorized Pins by **High → Normal → Low** for context packing. Within each tier, prefer the active REL, then the active PHY, then parents and farther ancestors in order of distance. Use stable owner and Pin IDs for any remaining ties. [Stored Pin priority](../../crates/reliquary-ego-store/src/model.rs#L40-L52)

Use the Inspector's authorized Pin lookup in the ordinary assistant turn, including for Pins omitted from the budgeted package. When a new user message clearly reaffirms or softens the standing guidance in a matched Pin, the assistant uses `modify_anchor` to move its saved priority one tier up or down within High, Normal and Low. Apply a tier the user names directly. Require a clear match to the Pin and its scope, and use the same owner and revision checks as other edits.

| Assistant tool | When to use it |
| --- | --- |
| `pin_anchor` | Create a Pin when the user asks to keep something in view whenever it applies or approves a proposed Pin. Supply the text and explicit PHY or REL owner. Accept a priority when the user requests or approves one. |
| `modify_anchor` | Edit a Pin at the user's request or adjust its priority after a clear reaffirmation or softening. Supply the owner, Anchor ID, expected revision and the fields to edit. A priority-only edit preserves the text. |
| `delete_anchor` | Remove an existing pin at the user's request. Supply the owner, Anchor ID and expected revision. |

The assistant can recognize pin requests in ordinary language. A request to remember something ordinarily uses the Memory workflow. Resolve ambiguous scope with the user before pinning. The write path verifies write access to the selected owner and checks the named Anchor and revision on edits and removals. Inspector edits and assistant tool writes use the same owner checks. Edits append revisions and removals append tombstones.

## Ego package in Hermes

Ego builds an ordered package from the active Identity, applicable Pins, the routine PHY profile and relevant points from authorized REL summaries. It fits that package to the budget supplied by Context Engine. Context Engine owns the final request, including placement, the current conversation and any cross-chat context. [Ego budget](https://github.com/Lokee86/Reliquary/blob/2b5bd0ea/docs/ego-cross-chat-context-plan.md#L51-L69)

The stock Hermes Context Engine plugin replaces the exact leading `SOUL.md` block with the approved Ego Identity and preserves the rest of the request. A mismatching prefix leaves the request intact. The participating profile disables its built-in `MEMORY.md` and `USER.md` via `memory.memory_enabled` and `memory.user_profile_enabled`. Pins and the routine PHY profile serve those roles. The bundled host passed the captured outgoing request checks on stock Hermes. [Ego host acceptance](../acceptance/ego-host-integration-2026-11-27.md) · [Profile settings](https://github.com/NousResearch/hermes-agent/blob/v0.23.0/website/docs/user-guide/features/memory.md#L285-L307)

## Ego package in Mercury

Mercury's native adapter supplies the same budgeted Ego package to its request builder. An approved Identity fills the persona slot. The existing `SOUL.md` path serves as the fallback. Selecting Reliquary disables Mercury's built-in `MEMORY.md` and `USER.md` notes. The disposable Mercury request check verified Identity placement, one copy of the rest of the Ego package, preservation of other prompt blocks and prior messages, and disabled built-in notes. [Ego host acceptance](../acceptance/ego-host-integration-2026-11-27.md)

## Observation creation

Perception synthesizes the proposed claim and its citations, generates draft receptors, back-checks the owner, verifies the exact draft in one request to the configured General Decision route, and finalizes through the owner writer. The original live Jev trial passed the publication decision on 24 fresh authored drafts. [Creation specification and implementation plan](observation-creation-spec-2026-11-24.md)

## Observation reconsideration

Core `v0.1.0` shipped the complete same-REL Observation lifecycle. After publication, Perception uses one batched request to the configured General Decision route to decide whether new evidence warrants review. Review and initial creation share the Verify contract for exact drafts. Pending standing governs recall and how upstream revisions affect claims that cite them. The original live Jev trial covered 30 Observations and 150 hits. [Reconsideration specification](observation-reconsideration-spec-2026-11-24.md) · [Core acceptance](../acceptance/perception-same-rel-2026-11-24.md)

Same-PHY Perception applies that lifecycle to private ordinary and relational Observations in the active PHY. It shares the settled PHY audit with Ego and reuses exact evidence, the decision contracts and dependent review. Normal recall ranks eligible PHY Observations alongside Memories whenever the active PHY is in scope. Freshness remains REL-only. [PHY Perception specification](phy-perception-spec-2026-11-27.md)

The original Hermes and Mercury acceptance exercised native Jev and shared Observation recall on the tested Core revision. Hermes v0.3.2 includes the copied-source deletion cascade. Mercury merged its matching integration upstream. Archiving keeps eligible knowledge available. Committed deletion and rewind remove the retired source and affected derived evidence from current retrieval. [Host acceptance](../acceptance/perception-host-integration-2026-11-24.md) · [Cascade acceptance](../acceptance/copied-source-deletion-cascade-2026-11-24.md) · [Hermes release](https://github.com/Lokee86/reliquary-hermes/releases/tag/v0.3.2) · [Mercury integration](https://github.com/itsflownium/mercury-hermes-rust-rewrite/pull/11)

## Implementation sequence and acceptance

The [homogeneity specification](rel-homogeneity-spec-2026-11-18.md) and [execution plan](rel-homogeneity-plan-2026-11-18.md) cover scope-free Core creation, Hermes role admission and legacy file compatibility. The [Core acceptance record](../acceptance/rel-homogeneity-2026-11-18.md) records the creation cut and original header verification.

For standards remediation: restore inventory → canonical docs → coverage/status → architecture review/enforcement → continuous checks → independent final acceptance. The spec contains the full criteria. An unavailable required gate remains an open item, never a successful check.

## Offline owner history migration

The [migration specification](owner-history-migration-spec-2026-11-18.md) and [execution plan](owner-history-migration-plan-2026-11-18.md) recover the offline converter and verifier and define the first proof on copies of the original 28-day REL and PHY. Both output files use native 2.1 admission.

The original pair passed independent retained-history comparison and native CLI, historical-read and grant checks. [Paired acceptance evidence](../acceptance/owner-history-migration-first28d-2026-11-18.md)

The original 14-day and Ellis pairs passed separate offline migrations with the same verification. All three native 2.1 pairs are now the frozen fixtures. [14-day and Ellis acceptance evidence](../acceptance/owner-history-migration-other-pairs-2026-11-19.md)

## Owner open performance

Buffered physical reads and reusable replay payloads reduced open time for all six 2.1 owners below their 2.0 references in the matched Windows comparison. Exact incomplete-tail recovery passed on both versions of the 28-day pair. All six missed the G5 peak-working-set target in that comparison. [Measured comparison](../acceptance/g5-owner-open-and-recovery-2026-11-20.md)

The local Hermes host admits each mounted owner once. Core can reopen a REL from a verified checkpoint and read older history on demand. On the synthetic year REL, store-specific replay reduced median first signed attach from 16.48 s to 5.61 s. [Checkpoint and mount specification](rel-checkpoint-open-spec-2026-11-20.md) · [Implementation plan](rel-checkpoint-open-plan-2026-11-20.md) · [Acceptance](../acceptance/rel-checkpoint-open-2026-11-23.md)

**Open follow-up — cold Hermes attach on the migrated 28-day pair.** With Core `d9ea3d49`, median logical reads fell from 2.323 to 1.553 GiB, while median elapsed time went from 2.63 to 2.82 s and median host peak working set rose from 192.4 to 211.6 MiB. Elapsed ranges overlapped across five fresh attaches per build on a busy Windows host. Profile where the host spends time and reaches peak memory during first attach. Compare against the recorded baseline on fresh copies with an empty REL checkpoint and verify the same owner cuts and historical Memory body. [Matched measurements and fixture details](../acceptance/rel-checkpoint-open-2026-11-23.md#first-attach-with-store-specific-replay)

A later Windows Core probe on a 426 MB imported REL measured 5.249 s with an empty checkpoint and 0.793 s reopening at the exact checkpoint extent. This measures Core admission on a separate workload. [Import receipt checkpoint measurements](../acceptance/rel-checkpoint-open-2026-11-23.md#import-receipts-at-checkpoint-scale)

## Open decisions

Cross-chat context selection remains a separate design. It would select existing branch compactions and their tails from the current REL. The Hermes and Mercury sources for those checkpoints and tails remain open. [Cross-chat plan](https://github.com/Lokee86/Reliquary/blob/2b5bd0eabfbac0a85f899d7d730220b5e8e93efa/docs/ego-cross-chat-context-plan.md)

A free-form REL type label remains optional. Cross-owner and PHY reconciliation, additional provider surfaces and a deployed daemon would each need a separate specification and acceptance.

## Related docs

- [Limits](../limits/current-limitations.md)
- [Document disposition](../development/document-disposition.md)
- [System](../architecture/system.md)

## Notes

A release record applies to its bundled revision. Later source updates have their own integration status.
