# Fixed-pool Dream for imports and live processing

Parent index: [Planning](./INDEX.md)

## Purpose

Use the same Dream pipeline for native imports and normal processing. Capture comparisons once, evaluate them in parallel, and save their results before applying them through the owner writer. Resume on writable reopen from the last saved step.

## Overview

Reuse the prototype's frozen candidate pool, canonical pair deduplication, parallel evaluation and ordered graph reduction. The scripted 128-Memory import took 33 seconds through durable settlement on the current path. The prototype took 22.6 seconds with one worker and 3.2 seconds with eight through graph projection. The production comparison must include durable publication on every path. [Synthetic trial results](../acceptance/bulk-dream-import-trial-2026-12-04.md)

## Capture and evaluate

1. Under the existing Dream worker lease, capture up to 128 ready first-cycle sources per owner in the existing source order. Start with whatever is ready, even one Memory. Imports use accepted import Memory IDs after the existing extraction, Entity and embedding readiness checks. Live processing uses accepted Insomnia outputs after the same prerequisites. A REL and its routed or active PHY have separate runs. Continue to prioritize ready first cycles. Due maintenance uses the same runner with one source and the existing 30-day Chronos eligibility. [Import stages](../../crates/reliquary-runtime-gateway/src/processing_stages.rs) · [Maintenance spec](dream-maintenance-spec-2026-12-04.md)
2. Rank against the normal eligible same-owner pool and the other ready first-cycle sources in the captured page. Admit those ready first-cycle Memories before their own settlement so they can be compared within the page. Exclude withdrawn, tombstoned, archived and superseded Memories, current graph neighbors and already judged pairs. Reuse indexed ranking and the active exact-reference lookup. Each source nominates up to 12 candidates, with up to one qualifying exact-reference candidate inside that limit. Deduplicate the union by unordered Memory IDs, remember which sources nominated each pair, and leave freed slots empty. [Candidate ranking](../../crates/reliquary-application/src/dream_candidates.rs) · [Exact-reference evidence](../acceptance/bulk-dream-import-trial-2026-12-04.md#live-dream-maintenance)
3. Save the capture before dispatch. Bind it to the owner, its import, live or maintenance scope, the accepted embedding profile and evaluation contract, the ordered sources, and the canonical pairs with their exact revision and body references. Bind the temporal and graph facts supplied to inference at capture as well. Workers use that fixed evidence for both classification and any required verification. Reuse the evaluator and its bounded retries. Start with a shared ceiling of eight in-flight Dream calls per runtime and honor endpoint backpressure. The worker count affects throughput only. [Existing evaluator](../../crates/reliquary-dream/src/evaluator_frontier.rs)

## Save and publish

- Store one open capture per owner in versioned append-only owner records. Save checked classifications and terminal verification results or explicit no-link outcomes in bounded pages of up to 16 updates. Flush at the page limit, when available work drains, and on orderly pause or backpressure. Save structured decisions, evidence references and completed retry counts. Use immutable owner revisions for source text. Work returned by a provider but lost before the next sync can repeat. A provider or transport failure leaves the relevant step pending.
- Once all selected pairs have an outcome, reduce the checked decisions in stable source and pair order, independent of worker completion. Use the existing organization rules, duplicate closure and owner authority to resolve competing proposals. Resolve archival before emitting incidental links for the capture. Publish the verified relation that causes an archival together with that lifecycle change. Preserve previously accepted graph history and suppress any other new link involving a Memory being retired by this capture.
- Publish through the existing owner writer in bounded Dream batches of at most 16 pairs. Bind each batch to its capture and covered pair keys in the same durable write as its graph changes, lifecycle changes and pair receipts. The writer checks the current grant, owner and workflow scope, active endpoints, source authority, revisions and graph constraints. Derive each write against the current graph. A graph version advance from this capture or an unrelated edit leaves its saved decisions reusable. An outside change to evidence used by a pending pair invalidates only that pair. Refresh its evidence if it remains eligible, or close it as ineligible. Closing ineligible work advances the capture without marking the pair as judged.
- After the relevant graph writes land, settle each eligible first cycle in source order. A canonical outcome can satisfy every source that nominated the pair. Attribute its direct receipt to one nominating source, preferring the later source when both nominated it. Keep the existing REL Freshness calculation, first-cycle admission, birth-cohort exclusions and native import Historical Freshness handoff. A retired source can finish under the existing archival settlement rule without promotion or Freshness credit. A withdrawn source follows the existing source-removal fence. The PHY uses the same settlement without Freshness. An empty eligible pass settles with zero calls. Advance import completion and maintenance cooldown after the corresponding accepted owner effects are durable. Close the capture when all its sources are accounted for and pick up the next ready page. [First-cycle settlement](../../crates/reliquary-owner-session/src/session/dream_initial.rs) · [Grouped Dream writer](../../crates/reliquary-owner-session/src/session/dream_batch.rs)

## Resume after interruption

On writable reopen, recover saved results, accepted batches and settlements from the owner. A saved classification awaiting verification resumes at verification. A terminal result awaiting publication goes straight to the writer. An accepted batch or settlement with a lost acknowledgement is already complete. Continue with its next outstanding step and reuse the saved capture even if additional Memories have arrived. The existing pause, retry and grant fences apply on dispatch and publication.

Check the accepted embedding profile and evaluation contract before reusing work. Native import resumes outstanding calls on the current configured routes, retaining valid saved outcomes and the model binding of each result. Normal processing uses its recorded route binding. A normal route mismatch holds the pending work under the existing route rules. Re-evaluate only unpublished results whose bound evidence or contract is invalid. An interrupted maintenance pass with accepted work completes from its receipt and accepted time.

Keep REL and PHY 2.1 headers, existing graph and settlement records, and their replay rules. The new reader opens existing owners and finishes any pending single-source frontier or maintenance pass through the existing path before enrolling that owner in the fixed pool. Carry the pending capture and result records through verified owner copies and checkpoint suffix replay. Leave completed captures out of the pending projection. Version the derived checkpoint if its retained state changes. Deploy the matching Core reader before writing fixed-pool records.

## Implementation sequence

1. Port the prototype's capture and ordered reduction into Application. Reuse the existing candidate indices, exact-reference selector and organization policy. Let the existing Dream evaluator report checked classification and verification steps separately so successful work survives a neighboring job's failure.
2. Add the capture and result records, bounded publication and first-cycle completion proofs to owner-session. Verify that replay restores each intermediate step and that the writer recognizes a previously committed batch and the sources it covered. Wire full replay, verified copy and checkpoint recovery in the same change.
3. Use the shared runner from native import, routed PHY, normal live Dream and due maintenance. Reuse the configured routes, worker lease, processing controls and diagnostics. Keep existing low-level single-source entry points for recovery and current callers. Run the focused acceptance and update the current processing and storage docs before release.

## Focused synthetic acceptance

| Check | Pass condition |
| --- | --- |
| **Matched import** | Run the current path, then the fixed pool with one and eight workers on copies of the staged 128-Memory fixture. Measure wall time through durable settlement, candidate work, and classifier and verifier counts. The fixed-pool runs have the same request inputs, accepted graph and settlements regardless of completion order. Confirm fewer requests and faster durable completion with eight workers on this fixture. Check supersession, preserved earlier links, excluded new links to retired Memories and historical Freshness against the fixture's expected outcomes. |
| **Exact references** | Reuse both crowded Q91 fixtures. Each missing Factual link survives reopen and needs just one classification for its pair, within the 12 nominations per source. The reference-free control gets ordinary nominations and no refill. |
| **Save and resume** | Interrupt after a checked classification sync and again after an accepted graph batch but before first-cycle settlement. Reopen and prove the saved classification goes straight to verification, the accepted graph batch stays single, and each eligible first cycle earns its effects once. Force one pending endpoint to change or lose source eligibility and confirm that unaffected results are reused and no stale result is written. Start from an owner that also contains an older single-source frontier to exercise adoption. |
| **Normal processing** | Process one ready Memory on a disposable REL and on its active PHY with scripted replies. Both settle without waiting for a full page. Advance an injected clock to exercise due maintenance on the same runner and confirm a restart leaves one cooldown receipt, no repeated judged pair and no PHY Freshness. |

## Related docs

- [Bulk Dream import prototype specification](bulk-dream-import-trial-2026-12-04.md)
- [Dream maintenance and exact-reference backfill](dream-maintenance-spec-2026-12-04.md)
- [Owner replay and checkpoints](../architecture/owner-session.md)
- [Current roadmap](roadmap.md#active-planning)

## Notes

Core implements this workflow. Acceptance uses disposable owners and scripted replies. The 128-source capture limit and eight-call ceiling are starting defaults based on the synthetic trial. Live provider capacity is unmeasured. [Durable import benchmark](../acceptance/bulk-dream-import-trial-2026-12-04.md#durable-import-benchmark)
