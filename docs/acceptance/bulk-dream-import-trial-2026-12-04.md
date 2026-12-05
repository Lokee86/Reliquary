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

## Historical graph and publication

- The current loop and fixed pool each resolved all 16 replacements and duplicate groups on the timing fixture. The current importer missed all 16 exception-to-prior-rule links. The fixed pool found all 16 and projected them alongside the replacement. The authored case also preserved the user-authored inactive relation, kept the separate scope independent, excluded initially archived and tombstoned candidates, and rejected unsupported relations.
- In the authored case, reversing the fixed-pool work order produced the same graph and lifecycle decisions. The stock writer retained the historical link across reopening when the link was written before the replacement archived its endpoint. Preparing a new comparison after archival removed that endpoint from the candidate list. A stale captured draft failed its recheck, and restart and retry added no duplicate receipt.
- The durable Freshness event used the exception's original Archive turn and retained its eligible pre-import root across reopening. The native historical scorer excluded all 16 imported Memories from receiving credit in that run, including earlier births from separate episodes. The written REL used that native policy. [Owner freshness inputs](../../crates/reliquary-owner-session/src/session/native_import_freshness.rs) · [Historical scoring](../../crates/reliquary-application/src/native_import_workflow/freshness.rs)

## Candidate discovery

Use 16 source samples spread across each generated REL, with the normal owner index and ranking. The fixture and open costs are separate from the query timings.

| Pool | Median rank time | Median index entries examined | Median body and vector reads per query | Peak working set for fixture, open and queries |
| --- | ---: | ---: | ---: | ---: |
| 10,000 Memories | 7.78 ms | 141 | 90 each | 87.7 MiB |
| 100,000 Memories | 8.27 ms | 141 | 92 each | 624.0 MiB |

Every query nominated 12 candidates and read at most 93 bodies and vector rows. Opening the generated REL grew from 0.78 s to 8.92 s. These samples show bounded per-query work and the cost of loading the larger owner and index.

## Notes

The trial supports moving forward with a durable fixed-pool design. Publication must retain verified links to prior versions across archival, uphold the existing source and ownership checks, and apply the existing historical Freshness rules. The local receipts, scripted runner, and exact prototype patch are retained under `.test-tmp/bulk-dream-trial-2026-12-04`.

## Related docs

- [Bulk Dream import trial specification](../planning/bulk-dream-import-trial-2026-12-04.md)
- [Current roadmap](../planning/roadmap.md#active-planning)
- [Dream stage in the current import](../../crates/reliquary-runtime-gateway/src/processing_stages.rs)
