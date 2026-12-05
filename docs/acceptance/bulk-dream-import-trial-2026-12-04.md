# Bulk Dream import trial results

Parent index: [Acceptance evidence](./INDEX.md)

## Purpose

Measure the effect of selecting Dream pairs from a fixed native import pool and evaluating those pairs in parallel. Check which historical relationships the current and proposed paths retain. [Trial specification](../planning/bulk-dream-import-trial-2026-12-04.md)

## Overview

Run the current ordered Dream loop and two fixed-pool variants on byte-identical copies of a staged 128-Memory import. The generated import has 16 groups, each with an earlier rule, an exception, an explicit replacement, an equivalent restatement, a distinct scope, and unsuccessful comparisons. The source turns are in their original order. Insomnia completed the exception after the replacement, which can happen when an earlier episode resumes. Entity Extraction and compatible vectors were ready before the timer started.

All responses came from a local scripted endpoint through the normal classifier and verifier parsers. Requests slept for 20 ms for classification and 30 ms for verification. A shared ceiling allowed eight concurrent requests. The fixed-pool runs had identical request-payload digests and projected graphs. Measurements are from two fresh-process samples per lane in forward and reverse order on Windows x86-64, Intel i9-11900H, Core `7555270f`, using a locked release build at optimization level 1.

## Matched timings

| Lane | Wall time samples | Median inference wall time | Classifier + verifier requests | Peak working set |
| --- | ---: | ---: | ---: | ---: |
| Current import through durable first-cycle Dream settlement | 33.00 s, 33.01 s | 31.08 s | 1,450 + 48 | 31.5 MiB |
| Fixed pool, one worker through graph projection | 22.63 s, 22.64 s | 22.29 s | 1,020 + 48 | 29.1 MiB |
| Fixed pool, eight workers through graph projection | 3.20 s, 3.21 s | 2.88 s | 1,020 + 48 | 30.4 MiB |

Eight workers reduced fixed-pool wall time by **7.1×**. The current importer spent 1.38 s on durable per-Memory publication and settlement within its measured wall time. Its total was 10.3× the eight-worker projection time. General fixed-pool publication remains open.

The fixed pool reduced 1,536 nominations to 988 pairs. Both layouts retried 16 invalid classifier replies twice. The fixed pool exercised 16 verifier rejections and resolved its accepted proposals with zero organization conflicts. The generated fixture made 29% fewer requests with a fixed pool. The smaller authored case made 116 requests in the fixed layout and 111 in the current layout, so the request reduction depends on candidate overlap.

At the measured 8.34 requests per imported Memory, a rate of 70 Memories per minute would require about **585 classification and verification requests per minute** for this mix. Provider latency, quotas and model quality require separate evidence.

## Durable import benchmark

Rerun the same staged 128-Memory import on byte-identical copies. Start after Entity Extraction and vector publication. Time first-cycle Dream, then the historical Freshness settlement and import seal. All lanes use the same Windows development build and scripted replies with 20 ms classification and 30 ms verification delays. Run serial, one worker and eight workers in forward and reverse order. Reopen each sealed copy and check its settled Memory receipts, graph and Freshness.

| Lane | First cycles, median | Through import seal, median | Reopen, median | Classifier + verifier requests |
| --- | ---: | ---: | ---: | ---: |
| Previous serial loop | 37.72 s | 37.78 s | 134 ms | 1,450 + 48 |
| Fixed pool, one worker | 26.56 s | 26.63 s | 128 ms | 1,020 + 48 |
| Fixed pool, eight workers | 6.92 s | 6.99 s | 140 ms | 1,020 + 48 |

The eight-worker lane sealed **5.4× faster** than the previous loop and made **29% fewer requests**. The fixed capture reduced 1,536 nominations to 988 distinct pairs. Checked results and their recovery metadata added about 420 KB to the sealed owner on this fixture. The fixed-pool runs matched request payloads, graph and Freshness across worker counts. They retained all 16 verified replacements and avoided new incidental edges to the Memories those replacements archived. The local runner and per-run receipts are under `.test-tmp/dream-fixed-pool-production`.

## Worker scaling

Rerun the 128-Memory fixed pool with a common ceiling of 128 in-flight scripted requests and the original 20 ms classification and 30 ms verification delays. Run each worker count twice, in forward and reverse order. All ten runs matched the original staged REL digest, the 1,020 classifier and 48 verifier requests, and the projected graph.

| Workers | Median projection wall time | Median inference time | Average requests in flight during inference | Speedup from eight |
| ---: | ---: | ---: | ---: | ---: |
| 8 | 3.220 s | 2.879 s | 7.7 | 1.00× |
| 16 | 1.846 s | 1.513 s | 14.7 | 1.74× |
| 32 | 1.227 s | 0.886 s | 25.1 | 2.62× |
| 64 | 0.922 s | 0.590 s | 37.6 | 3.49× |
| 128 | 0.846 s | 0.519 s | 42.8 | 3.81× |

Going from 64 to 128 workers saved 76 ms, about 8% of wall time. Both runs reached their configured concurrency briefly, while average concurrency rose from 38 to 43. Candidate capture consistently took 0.33–0.34 s. The benchmark ends at graph projection and uses scripted provider timing. The repeat build kept optimization level 1 for the measured path and built the unrelated Lore and Lore Revision dependencies at level 0. Local receipts and the repeat runner are under `.test-tmp/bulk-dream-workers`.

## Historical graph and publication

- The current loop and fixed pool each resolved all 16 replacements and duplicate groups on the timing fixture. The current importer missed all 16 exception-to-prior-rule links. The fixed pool found all 16 and projected them alongside the replacement. The authored case also preserved the user-authored inactive relation, kept the separate scope independent, excluded initially archived and tombstoned candidates, and rejected unsupported relations.
- In the authored case, reversing the fixed-pool work order produced the same graph and lifecycle decisions. The stock writer retained the historical link across reopening when the link was written before the replacement archived its endpoint. Preparing a new comparison after archival removed that endpoint from the candidate list. A stale captured draft failed its recheck, and restart and retry added no duplicate receipt.
- The durable Freshness event used the exception's original Archive turn and retained its eligible pre-import root across reopening. The native historical scorer excluded all 16 imported Memories from receiving credit in that run, including earlier births from separate episodes. The written REL used that native policy. [Owner freshness inputs](../../crates/reliquary-owner-session/src/session/native_import_freshness.rs) · [Historical scoring](../../crates/reliquary-application/src/native_import_workflow/freshness.rs)

## Candidate backfill

Compare active Dream links from the current importer, the fixed pool with its original top-12 nominations, and the fixed pool that refills duplicate slots from its top 16. Reserve the entire original union of nominated pairs before refilling a vacancy. Use the production ranker, the usual publication path for the current importer, and scripted judgments for all three lanes.

Neither of the two original fixtures had a link found only by the current importer. On the generated 128-Memory REL, refilling used **282 extra requests** and added zero links. The fixed-pool projection retained 81 active Dream links, including all 49 emitted by the current importer.

The crowded fixtures planted a valid link from a production waiver to handbook entry Q91. The rule and waiver were ready first in the current importer while older sandbox records were still waiting for Dream. In the fixed pool, those sandbox records outranked the true match despite their different scope.

| Synthetic fixture | Current import | Fixed pool | Fixed pool with refill |
| --- | --- | --- | --- |
| Original 128 Memories | 49 links, 1,498 requests | 81 links, 1,068 requests | 81 links, 1,350 requests |
| Q91 with 12 lookalikes | Found the link, 105 requests | Missed the link, 90 requests | Recovered rank 13 on one extra request, 91 requests |
| Q91 with 16 lookalikes | Found the link, 153 requests | Missed the link, 138 requests | Missed the link with a top-16 refill, 140 requests |

In both crowded cases the true pair fell outside both initial shortlists, so the missing coverage came from the ranking cutoff before deduplication. A bounded refill recovered the closer miss. These fixtures establish the failure mode and measure the request cost. Its frequency on real Memories remains unmeasured. Local receipts and the prototype patch are under `.test-tmp/bulk-dream-backfill`.

## Exact-reference backfill

Rerun the same three staged RELs with scripted replies. Use the owner’s lexical index to find candidates, then check for the same whole identifier such as `Q91` in both Memory bodies. Check up to four identifiers per source, skip identifiers with more than four eligible index hits, and nominate at most one extra pair per source. Keep the original ranked pairs and use slots freed by deduplication. Dream's ordinary classifier and verification policy decide the relationship.

| Synthetic fixture | Fixed pool | Exact references with per-source vacancies | Exact references with shared vacancies |
| --- | --- | --- | --- |
| Original 128 Memories | 81 links, 1,068 requests | 81 links, 1,068 requests | 81 links, 1,068 requests |
| Q91 with 12 lookalikes | Missed Q91, 90 requests | Found Q91, 91 requests | Found Q91, 91 requests |
| Q91 with 16 lookalikes | Missed Q91, 138 requests | Missed Q91, 138 requests | Found Q91, 139 requests |

Neither Q91 Memory had a vacancy of its own in the harder case. The batch had 78 vacancies across other Memories, so the shared variant could spend one on the waiver-to-rule comparison. It recovered both planted misses for two extra classifier requests total and preserved every original active Dream link. The control had no qualifying identifiers. The trial measures candidate coverage and request count on scripted cases through graph projection. Local receipts and the prototype are under `.test-tmp/bulk-dream-references`.

### Live Dream maintenance

The Core maintenance check rebuilt the two crowded Q91 cases with active Memories. Ordinary ranking omitted the pair in both directions. The maintenance shortlist recovered the Factual relation in each case within 12 comparisons per source. Reopening after the group batch completed the pending cooldown without classifying the pair again. A reference-free 128-Memory control used the same shortlist as ordinary ranking. [Implementation checks](../../crates/reliquary-application/src/live_processing/dream_maintenance/tests.rs) · [Maintenance specification](../planning/dream-maintenance-spec-2026-12-04.md)

## Candidate discovery

Use 16 source samples spread across each generated REL, with the normal owner index and ranking. The fixture and open costs are separate from the query timings.

| Pool | Median rank time | Median index entries examined | Median body and vector reads per query | Peak working set for fixture, open and queries |
| --- | ---: | ---: | ---: | ---: |
| 10,000 Memories | 7.78 ms | 141 | 90 each | 87.7 MiB |
| 100,000 Memories | 8.27 ms | 141 | 92 each | 624.0 MiB |

Every query nominated 12 candidates and read at most 93 bodies and vector rows. Opening the generated REL grew from 0.78 s to 8.92 s. These samples show bounded per-query work and the cost of loading the larger owner and index.

## Notes

The trial supports moving forward with a durable fixed-pool design. Publication retains previously accepted graph history and uses the existing source, ownership and historical Freshness rules. Further backfill targets active Memories. The relation causing an archival is sufficient for the archived Memory. The local receipts, scripted runner, and exact prototype patch are retained under `.test-tmp/bulk-dream-trial-2026-12-04`. [Dream maintenance specification](../planning/dream-maintenance-spec-2026-12-04.md)

## Related docs

- [Bulk Dream import trial specification](../planning/bulk-dream-import-trial-2026-12-04.md)
- [Fixed-pool production specification](../planning/dream-fixed-pool-spec-2026-12-04.md)
- [Current roadmap](../planning/roadmap.md#active-planning)
- [Dream stage in the current import](../../crates/reliquary-runtime-gateway/src/processing_stages.rs)
