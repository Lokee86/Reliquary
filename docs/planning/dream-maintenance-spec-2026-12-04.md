# Dream maintenance and exact-reference backfill

Parent index: [Planning](./INDEX.md)

## Purpose

Restore the original 30-day Dream cooldown so active, settled Memories get another chance to find missed connections. Use rare exact references to reach useful pairs outside the ordinary ranked shortlist. Both Q91 fixtures recovered the missed waiver-to-rule link for one extra scripted classification each when the trial could reuse a batch vacancy. [Synthetic evidence](../acceptance/bulk-dream-import-trial-2026-12-04.md#exact-reference-backfill)

## Overview

Run maintenance in normal configured Dream for each writable REL and the active writable PHY. Both ends of a comparison belong to the same owner and are active when captured and when accepted. A verified supersession can publish the relation and the archival it causes in one batch. Ordinary new relations between active Memories are the backfill target. Carry previously accepted relations in append-only graph history. A decision already recorded for a pair stays settled, including a decision to produce no link. [Live Dream](../../crates/reliquary-application/src/live_processing/dream.rs) · [Pair ledger](../../crates/reliquary-owner-session/src/session/dream_pairs.rs)

## Cadence

- Port `ProcessingCadence`, `processing_epoch`, `epoch_has_advanced` and `cadence_elapsed` from `f431401e:src/chronos/chronos_processing_epoch.rs` into `reliquary-chronos`, with the original boundary tests. Chronos receives explicit times and computes eligibility. Application and the owner resolve source time and record completion. The interval is 30 elapsed days. With authoritative source time `P` and wall time `T`, the epoch is `floor(max(0, T - P) / 30 days)`.
- Prefer accepted Archive or Episode provenance for a REL and fall back to the Memory's stored source time. A PHY uses its stored source time. With neither available, allow the next run 30 days after the last successful processing time or the recorded enrollment time. A processing timestamp supplies scheduling evidence only.
- A new Memory runs its first pass as soon as it is ready. Once it settles, seed the current epoch and wall time from the first-settlement handoff. For an existing 2.1 owner, initialize active `knowledge` and `canonical` Memories in bounded metadata pages. For each Memory without a cooldown record, the first maintenance enrollment satisfies its current epoch without an inference call, including imported or migrated Memories already active on adoption. An open first pass must settle before enrollment. Reopen resumes from the stored baseline. A dated Memory first settled at age 45 days becomes eligible at age 60 days. After a gap of several epochs, schedule a single pass for the current epoch. [First-settlement stream](../../crates/reliquary-owner-session/src/records/dream_settlement.rs)
- Use the existing configured Dream route, processing limits and owner worker lifecycle. Start the managed check on writable owner enrollment so an idle, mounted owner can become due without a new turn. Use the same eligibility in the normal Dream drain. Give ready first-cycle work priority and allow one maintenance source in flight per owner. Page the existing active Memory metadata and cache the next due time so an idle tick does not reread the web or its bodies. Reuse pause, retry, mount, configured-route and native-import fences. A closed owner resumes on its next writable open. [Live processing coordinator](../../crates/reliquary-runtime-gateway/src/instance_processing.rs) · [Owner worker leases](../../crates/reliquary-runtime-gateway/src/owner_workers.rs)

## Candidate selection

1. Use current `knowledge` or `canonical` Memories with available bodies and eligible source authority. Apply the same REL source-removal and PHY routed-source checks used by normal owner processing. Exclude self-pairs, current graph neighbors, and evaluated unordered pairs before assigning slots. Archived, superseded, tombstoned and source-removed Memories are ineligible on either side. An archived Memory's relation to what archived it is sufficient. [Current candidate filter](../../crates/reliquary-application/src/dream_candidates.rs) · [Source eligibility](../../crates/reliquary-owner-session/src/session/source_eligibility.rs)
2. From the source body, check up to four distinct compact identifiers in lexical order. Start with the tested syntax of one to eight uppercase ASCII letters followed by one to eight digits. Treat a longer alphanumeric, hyphenated or underscored token as a whole. Look up each identifier in the existing owner-local term index. Read up to five postings and skip the identifier if a fifth exists. Verify the same complete, case-sensitive token in the candidate body and apply the common filters. Choose one eligible candidate at most, with stable Memory ID order breaking ties within a token. `Q910`, `Q91-2` and `q91` do not match `Q91`. This lookup works outside the ordinary ranking window. [Owner term index](../../crates/reliquary-owner-session/src/session/dream_read_query.rs)
3. Rank the usual 12 eligible candidates. If the exact match falls outside that list, use one slot for it and retain the top 11 ranked candidates. Otherwise keep the ordinary shortlist and count each pair once. Reuse the compatible Memory vectors and the existing bounded vector stage for missing prerequisites. A reference nominates a pair. The existing Dream classifier, citation checks, selective verifier and organization rules decide its result. [Candidate limits](../../crates/reliquary-dream/src/candidate_config.rs) · [Evaluator and publication preparation](../../crates/reliquary-application/src/dream_batch_workflow.rs)

## Publication and recovery

- Store owner-local maintenance metadata alongside Dream evidence without advancing semantic clocks. Retain the cadence version, the last satisfied epoch and completion time per Memory, and one pending pass identity per owner while maintenance runs. The pending record binds the source, cadence basis and target epoch to a stable batch publication ID. Reuse the existing grouped Dream batch for graph, lifecycle and pair receipts. For an empty frontier, complete the epoch directly in the maintenance metadata with zero model calls.
- Before accepting a batch, recheck the owner lease and grants, configured route, current source and target revisions and bodies, source eligibility, graph cut and pair ledger. If an endpoint retires while inference is in flight, discard the stale draft and select again from current active Memories. Where this pass itself archives an endpoint, publish the verified archival relation and suppress incidental new links to that endpoint. First-cycle admission and Freshness settlement run only on first-cycle work. [Owner batch validation](../../crates/reliquary-owner-session/src/session/dream_batch.rs)
- Write the completion only after the grouped batch is durable. On restart, a pending pass with an accepted batch receipt finishes the checkpoint from that receipt without another comparison. A pending pass without an accepted batch can recapture current inputs when due. If time moved ahead, use the latest epoch for uncommitted work. Route failure, backpressure or stale authority leaves work eligible under the existing retry policy. Completion advances through the epoch at the accepted time, or resets the fallback deadline from that time.
- Keep the REL and PHY 2.1 headers and existing graph and initial-settlement record encodings. Owners without maintenance metadata open normally and enroll lazily. Replay the new metadata through owner-session and preserve it in verified owner copies. Carry the same state through cached REL reopen and suffix replay. Version the private derived checkpoint if its layout changes. [Owner replay and checkpoints](../architecture/owner-session.md)

## Implementation sequence

1. Port the Chronos arithmetic and establish the owner-local cadence and completion records. Connect enrollment to accepted active Memory metadata and first settlements. Verify full and cached reopen before enabling inference scheduling.
2. Add one exact-reference candidate slot to the maintenance shortlist. Reuse the ordinary ranking, evaluator and batch publisher. Validate active endpoints and archive-causing changes at the writer. Prove the two Q91 cases and the total request bound before wiring timed dispatch.
3. Enroll and drive Dream maintenance through the configured owner lifecycle and normal Dream drain. Reuse the existing Dream lease, diagnostics and retry path. Native host wiring supplies the same configured runtime and authorized owner set. Verify scheduled work on a quiet mounted owner and recovery after stop or reopen, then update the current behavior docs.

## Focused synthetic acceptance

| Check | Pass condition |
| --- | --- |
| **Cooldown and enrollment** | Reuse the original Chronos cases and an injected clock. Check the instant before and at an epoch boundary, the 45-to-60-day example, the missing-source 30-day fallback, and reopening after several missed epochs. Start with a current 2.1 owner lacking maintenance metadata. An old cohort and a newly settled imported Memory earn their baseline with zero maintenance calls. |
| **The two Q91 misses** | Reuse the 12- and 16-lookalike synthetic Memory sets with scripted replies and eligible active endpoints. With both endpoints due, each previously missed waiver-to-rule pair is classified once and its Factual relation is accepted. A per-source frontier stays within 12 comparisons in both cases. Use the existing 128-Memory control to check zero exact-reference overhead when no identifiers qualify. Reuse those fixtures to cover a token lookalike, a common reference and an already judged no-link pair. |
| **Writer and recovery** | Exercise the same compact case on a REL and a PHY. Force a selected endpoint to become archived or lose source authority before commit and verify zero stale relations or pair receipts. In a valid batch, keep the relation causing a verified archival and exclude incidental new links to that endpoint. Stop after a durable batch and before checkpoint completion. Then reopen and verify one result, no duplicate inference for that batch, no additional first-cycle Freshness, and the same next eligibility. |
| **Normal dispatch** | Advance a controlled clock while a writable owner is mounted and idle. Its existing Dream path runs due work without a new turn while giving ready first-cycle work priority. Exercise an empty frontier and a paused or unmounted owner. An empty frontier completes with zero provider calls, and reopening a deferred owner selects only the current epoch. |

Use disposable owners and scripted endpoints. Count classifier and verifier requests independently. The acceptance gate is the normal owner processing path recovering both misses within its existing comparison limit and reopening with the same durable decisions.

## Related docs

- [Current roadmap](roadmap.md#active-planning)
- [Bulk Dream import and exact-reference trial results](../acceptance/bulk-dream-import-trial-2026-12-04.md)
- [Semantic processing ownership](../architecture/semantic-processing.md)

## Notes

The Q91 trial ended at graph projection and spent vacancies from a captured batch. The tests above exercise the proposed single-source limit through the native writer and the normal owner worker.
