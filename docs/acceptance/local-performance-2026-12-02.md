# Local Reliquary performance on Windows

Parent index: [Acceptance evidence](./INDEX.md)

## Purpose

Record the matched owner admission, native startup, and recall runs for the local performance change. [Specification](../planning/local-performance-spec-2026-12-01.md)

## Overview

The reference machine used Windows x86-64 on an i9-11900H and the same C drive for all samples. Core began at `aa4d8803`. The candidate includes `7df03f19`, which retains validated frame prefixes for subsequent replay scans within a 16 MiB index budget. A larger index falls back to the existing sparse directory. Full validation and the owner file format stay the same. [Container replay](../architecture/storage.md#lifecycle-mutation-and-recovery)

The Core and native pairs used locked offline release builds at `opt-level=1`, three fresh processes per variant, and alternating variant order. Compilers were idle when the timed lanes started. File copying, hashing, independent verification, and checkpoint priming took place outside measured admission. Staging warmed the filesystem cache. An empty checkpoint is a new copy with no application checkpoint.

## Owner admission

The 28-day pair includes an 83,691,741-byte REL and a 1,706,572-byte PHY. The larger imported REL is 433,288,043 bytes. Wall times are median milliseconds with the observed range in parentheses. Logical reads are process medians and peak working set is the maximum across the three processes, both in MiB.

| Owner and mode | Baseline wall | Candidate wall | Logical reads | Peak working set |
| --- | ---: | ---: | ---: | ---: |
| 28-day REL, empty checkpoint | 1,321 (1,270–1,347) | 1,055 (1,055–1,062) | 1,698 → 519 | 118.8 → 141.6 |
| 28-day REL, verified checkpoint | 489 (454–490) | 488 (481–499) | 112.6 → 112.6 | 101.9 → 101.8 |
| 28-day PHY, full replay | 30 (26–35) | 26 (25–26) | 22.9 → 10.9 | 16.1 → 16.8 |
| Large REL, empty checkpoint | 5,777 (5,751–5,794) | 4,804 (4,647–4,890) | 6,851 → 2,537 | 175.2 → 183.1 |
| Large REL, verified checkpoint | 855 (822–881) | 886 (852–921) | 471.0 → 471.0 | 151.1 → 151.0 |
| Large REL, verified suffix replay | 869 (852–900) | 928 (870–952) | 470.9 → 470.9 | 151.6 → 151.6 |

The 28-day and large REL first opens improved by 20% and 17%. Median process CPU time moved from 1.33 to 1.06 s and from 5.73 to 4.77 s. The 28-day first-open peak working set increased by 22.8 MiB, and the larger REL peak increased by 8.0 MiB. The 28-day leased checkpoint reopen meets its 1.5 s budget. Checkpoint sizes were 32.75 MiB and 57.70 MiB.

Every owner matched independent verification. The writable REL mount reported full replay and exact checkpoint admission at the expected cuts. A 706-byte append on each larger copy reopened through seeded suffix replay. Suffix admission returned the committed Memory and retained Archive turn. Its owner cut matched independent full verification. The older Memory revision and Archive turn also agreed across baseline and candidate. Their median candidate reads after an exact reopen were 0.11 ms and 0.06 ms on the 28-day REL, and 0.11 ms and 36.89 ms on the larger REL. The frozen input hashes were preserved.

## Configured native startup

Hermes used the signed native host at `d8022989` with the copied pair. Mercury used its private gateway at `aeade1b4` with the copied REL in its writable General slot and the copied PHY active. The candidate binaries used the same host sources with the Container change. Mercury linked the same locally cached Release Opus library for both variants. Each startup observed the expected owner IDs and checkpoint mode.

| Host and mode | Readiness median | First owner-backed response median | First response range, baseline and candidate | Peak working set |
| --- | ---: | ---: | --- | ---: |
| Hermes, empty checkpoint | 1.79 → 1.23 s | 2.06 → 1.52 s | 1.97–2.29 s and 1.50–1.95 s | 122.2 → 142.8 MiB |
| Hermes, verified restart | 0.65 → 0.61 s | 0.93 → 0.90 s | 0.89–0.99 s and 0.88–1.06 s | 111.7 → 111.8 MiB |
| Mercury, empty checkpoint | 1.77 → 1.29 s | 4.65 → 4.05 s | 4.29–5.08 s and 4.00–4.09 s | 196.3 → 195.9 MiB |
| Mercury, verified restart | 0.63 → 0.60 s | 3.73 → 3.38 s | 3.36–3.95 s and 3.37–3.70 s | 193.0 → 193.0 MiB |

Readiness is discovery in Hermes and the ready line in Mercury. Hermes returned 20 Memories from its signed list operation in each trial. Its median signed attachment on verified restart was 0.70 s against the 2.5 s budget. Native and Python process counters are recorded individually in the samples. Mercury executed the authorized Archive query using recorded compatibility probes and one query embedding over loopback. The copied Archive had no excerpts visible under the disposable profile's source binding. The authored native Memory write and reopen smoke passed on both Mercury builds.

## Archive and ordinary recall

The same 20 stored queries matched ordered top-10 reference results for exact and hybrid Archive search across lexical index publication and reopen. The 28-day REL had 2,882 vectors with 1,024 dimensions. Publishing its lexical index added 1,980,645 bytes to the disposable REL.

| Archive query | Lexical index | Baseline first / steady median | Candidate first / steady median |
| --- | --- | ---: | ---: |
| Exact | In memory | 1.59 / 0.49 ms | 1.26 / 0.48 ms |
| Exact | Published | 0.57 / 0.49 ms | 0.72 / 0.61 ms |
| Hybrid | In memory | 2,704 / 6.25 ms | 2,044 / 5.52 ms |
| Hybrid | Published | 20.15 / 6.44 ms | 16.33 / 5.51 ms |

The repeatable first-query improvement came from publishing the lexical index on the test copy. The before-publication hybrid ranges for the two Core builds overlapped. Publication remains an existing explicit operation. [Archive index command](../reference/cli.md#command-families)

The authored ordinary recall trial ran 60 queries in each condition. Median query time was 0.333 ms idle and 0.324 ms while Dream waited for scripted classification. Both conditions returned the same two Memories and cited Observation. Each of the three runs recorded one durable Dream commit and one confirmed Freshness award. Retried work left the append extent stable, and reopening verified the receipts.

## Historical full-verification comparison

Both archived 2.0 and current 2.1 full-verification commands admitted the expected owners. On the 28-day pair, the 2.1-to-2.0 wall ratios were 0.110× for REL and 0.461× for PHY. Peak working-set ratios were 1.818× and 1.594×, above the historical 1.15× target. The 2.0 executable used default release optimization and the current CLI used `opt-level=1`. G5 remains open for a matched build comparison across all six owners. [Historical G5 results](g5-owner-open-and-recovery-2026-11-20.md)

The matched current 2.1 CLI check attributed a 22.8 MiB increase to the candidate on this REL. The verified-open median moved from 1,121 to 801 ms and peak working set from 204.4 to 227.2 MiB. The PHY median moved from 43 to 42 ms and its peak from 16.6 to 17.3 MiB.

## Notes

The container tests, index-budget fallback check, and repository formatting, architecture, and documentation checks passed. All inference in the trials used local scripted replies and stored vectors. The build pins, SHA-256 hashes, timings, counters, and run scripts are retained under `.test-tmp/local-performance-measurements` in the isolated Core worktree. [Benchmark workflow](../../tools/local-performance/README.md)

## Related docs

- [Local performance specification](../planning/local-performance-spec-2026-12-01.md)
- [REL checkpoint acceptance](rel-checkpoint-open-2026-11-23.md)
- [Current roadmap](../planning/roadmap.md)
