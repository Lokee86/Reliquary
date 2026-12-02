# Reliquary local performance

Parent index: [Planning](./INDEX.md)

## Purpose

Measure where Reliquary spends time and memory opening real owners, starting its hosts, and serving recall while local processing runs. Fix a repeatable bottleneck and rerun the same workload to verify the improvement.

## Overview

Use Windows as the reference machine. Benchmark locked optimized builds on disposable copies, with stored vectors and scripted loopback replies. Run this work before live status, recovery, and operator controls. Keep live profiles, ongoing processing, and paid inference outside the trial. Keep owner formats and product behavior compatible.

The previous Core, Hermes, and G5 measurements used different operations and builds. Preserve those labels when comparing results. [Checkpoint acceptance](../acceptance/rel-checkpoint-open-2026-11-23.md) · [G5 comparison](../acceptance/g5-owner-open-and-recovery-2026-11-20.md)

## Workloads

| Workload | Timed operation | Verification |
| --- | --- | --- |
| Core open | Mount the frozen 28-day REL and PHY and the larger imported Reliquary REL through `Gateway::mount_owner_path` in fresh processes. Measure REL admission with an empty checkpoint and at a verified exact checkpoint. On the larger REL, append one bounded write to the same physical file, then reopen from the prior verified prefix. | Require the diagnostic mode for each sample. Verify owner IDs and cuts against independent full verification. Verify the committed Memory after suffix replay, an older Memory revision, and a retained Archive turn. Compare their digests and exact references. Time historical reads separately. |
| Hermes and Mercury startup | Start the normal signed Hermes host and the Mercury native gateway on isolated profiles bound to the same 28-day copies. Time through the first successful authorized response backed by the staged REL, with an empty checkpoint and on a verified checkpoint restart. | Report process readiness, owner admission, and first response separately. Confirm both owners are mounted and record Hermes Python and native counters separately. Run one ordinary authorized smoke for each host affected by a change. |
| Archive recall | Reuse the ignored Archive search benchmark with 20 stored-vector queries. Measure first and steady exact and hybrid calls, with the lexical index state recorded. | Require ordered reference parity and identical admissible results across the corresponding reopen. |
| Mixed recall | Use authored REL and PHY Memories and Observations with citations. Time the same ordinary recall with workers idle and while a bounded scripted Dream pass is in progress on the same disposable REL. | Prove overlap from clocks, compare ranked results and citations, verify one durable Dream publication, and check that confirmed delivery still earns Freshness. |
| Historical G5 | Reuse the archived 2.0 and current 2.1 full-verification commands on corresponding verified copies. Start with the 28-day pair. | Report latency and peak-working-set ratios for each owner. Close the historical G5 target only with all six matched owners passing. |

A checkpoint miss means a new disposable path has no application checkpoint. The OS filesystem cache may be warm. A verified reopen retains the same physical REL and its application checkpoint. A suffix sample counts only when diagnostics report bounded replay from the checkpoint after the durable write.

## Comparison method

- Pin the source revisions, lockfiles, build flags, executable hashes, owner hashes and sizes, machine, and drive. Prepare files and verify hashes and custody outside the timed operations. Confirm input bytes at the end.
- Run three matched fresh-process samples per case with builds idle and alternate the version order. Add two matched samples if the variation could change the conclusion. Report individual samples, median and range.
- Capture wall time, process CPU, current and peak working set, private bytes, logical reads and writes, checkpoint size, and admission mode. Use the current diagnostic events for phase boundaries. Profile an isolated repeat separately if those events cannot attribute the dominant cost.
- Use existing benchmarks, startup harnesses, and authorized APIs. Keep scripts opt-in and reports local. Share source and binary pins, workload names, timings, parity and limits in a short acceptance record without owner text, credentials, or live profile data.

## Implementation order

1. Add the reproducible runners and freeze the baseline before editing the hot path. Verify that the copied fixture and checkpoint modes match what the trial claims to measure. Use the retained G5 comparison as the separate full-verify control.
2. Use the baseline to choose a repeated bottleneck in Core, a host, or local recall. Confirm the owning phase with one focused profile. Change the smallest relevant path and preserve durable admission, authorization, ranking, provenance, and Freshness semantics.
3. Rerun the same workloads against the baseline and candidate. Run the affected owning-layer tests and the relevant host smoke. Record the result, update the roadmap, and carry forward any threshold or workload still open.

## Acceptance

- Verify ordinary Core and host operations against the expected owner and cut, the committed write across restart, the retained Memory and Archive reads, and the mixed recall and delivery checks.
- Show an improvement outside matched-run variation in the selected bottleneck. Report regressions visible in adjacent workloads. Keep or change the smallest patch based on the measurements.
- Recheck the prior 28-day budgets of 1.5 s for a leased Core checkpoint reopen and 2.5 s for configured Hermes attachment. Report launch through first response separately. Full verification retains its separate historical G5 limits of latency below 1.10× and peak working set below 1.15× relative to 2.0.
- Record any workload or target that remains open with the specific evidence still needed. Leave raw inputs and logs in isolated local storage.

## Notes

Phase attribution can use a larger workload or a separate instrumented process when the ordinary timing shows a repeatable cost. Keep that run out of the matched baseline and candidate samples. A change in the optimized build profile also requires its own baseline.

## Related docs

- [Current roadmap](./roadmap.md#active-planning)
- [Runtime diagnostics](../operator-workflow.md#read-runtime-diagnostics)
- [Development workflow](../development/workflow.md)
