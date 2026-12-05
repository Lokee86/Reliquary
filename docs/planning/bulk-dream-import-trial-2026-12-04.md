# Bulk Dream import trial

Parent index: [Planning](./INDEX.md)

## Purpose

Test whether Dream can compare a fixed pool of Memories in parallel during a native import, then resolve the graph and preserve dated history. At 12.5 settled Memories per minute, Dream alone takes about 5.6 days for 100,000 Memories. Finishing that work in 24 hours would take about 70 settled Memories per minute. Use that rate as a sizing reference for the trial.

Use one local trial runner with copies of a disposable REL, authored or generated data, and scripted inference. Reuse the native import fixtures and the ordinary classifier and verifier validation. Keep live processing, PHY, release changes, and paid inference outside the trial.

## Overview

Start each run from a copy of the same accepted native import, after Insomnia, Entity Extraction, and Memory vector preparation. Pin the owner, import ID, source and graph cuts, Memory revisions, embedding profile, candidate limits, and request contracts.

| Run | Candidates | Inference |
| --- | --- | --- |
| Current import | Rebuild each frontier after the preceding Memory settles. Use the normal import loop. | One Memory at a time. |
| Fixed pool, one worker | Select from the same captured pool and graph cut throughout. | One comparison at a time. |
| Fixed pool, eight workers | Use the exact same nominations and request inputs as the fixed-pool run with one worker. | Overlap independent pairs. A pair's classification precedes any required verification. |

The two fixed-pool runs isolate scheduling. Comparing the current import with the one-worker fixed-pool run shows which pairs and decisions change with the new candidate policy. Script replies for the exact request variants exercised by each run. Record changes to model inputs and missing fixture replies separately. [Current import loop](../../crates/reliquary-runtime-gateway/src/processing_stages.rs) · [Pair evaluator](../../crates/reliquary-dream/src/evaluator.rs)

## Trial workflow

1. **Capture the comparison pool.** Include eligible Memories from the accepted import and the eligible preexisting Memories in that REL at the captured cut. Use the same archived and withdrawn exclusions at capture. An imported Memory can be a candidate before its own Dream pass settles. If a trial decision would archive it, keep the captured revision available as evidence for this import. Reuse Dream's owner-local semantic, lexical, and temporal ranking and its default limit of 12 candidates per source. Freeze nominations against the captured pool and deduplicate the same canonical pair and exact request. Use the captured revisions and graph context for both fixed-pool runs. [Candidate ranking](../../crates/reliquary-application/src/dream_candidates.rs) · [Current import readiness](../../crates/reliquary-owner-session/src/session/native_import_postprocessing.rs) · [Canonical pair context](../../crates/reliquary-dream/src/pair_context.rs)
2. **Evaluate the nominated pairs.** Keep the existing schema, quote checks, and verification policy. Use a bounded pending queue and one shared simulated request limit. Reuse a response only for an identical request at the same captured cut. Keep verified results distinct from rejected or incomplete work. Missing evidence or a failed verification cannot produce a link. [Pair classifier](../../crates/reliquary-dream/src/classifier.rs) · [Verifier](../../crates/reliquary-dream/src/verifier.rs)
3. **Resolve the proposed graph.** In a disposable projection, collect accepted links before applying lifecycle effects. Reuse Dream's existing organization rules for duplicate representatives, supersession, and protection of user-authored relations. Feed the same accepted decisions to the reducer in a stable order based on recorded import order and Memory IDs. Report any conflict the existing rules cannot resolve. Use source time and scope to interpret the evidence. A newer timestamp alone does not justify supersession. Preserve verified links to prior versions as historical evidence, with the current chain determined by verified supersession. [Organization policy](../../crates/reliquary-dream/src/organization.rs) · [Classification contract](../../crates/reliquary-dream/src/classifier_schema.rs)
4. **Check historical effects and publication.** Run the existing historical Freshness scorer against the proposed result. Use the source's original Archive turn. Credit only eligible Memories from a different birth cohort that existed before that turn. Use one accepted comparison receipt per pair, regardless of how many nomination lists contain it. Check the owner, import, source visibility, exact revisions, and applicable active grants at the publication boundary. Prove the representative result on a disposable REL through the existing writer and fresh reopen wherever the current contract supports it. The writer rejects most decisions involving an already archived endpoint. If it rejects an otherwise valid historical result, retain the projected result in the trial report and name the required publication change. Keep the existing validation active. [Historical scoring](../../crates/reliquary-freshness/src/historical_dream.rs) · [Owner publication checks](../../crates/reliquary-owner-session/src/session/dream_batch.rs)

## Focused cases

Author a small fixture with a few connected clusters. Set expectations from the exact cited passages before running any variant.

| Case | Expected result |
| --- | --- |
| Historical note and later replacement | January has a 30-day retention policy, February records an exception, and March explicitly replaces the policy with a 60-day rule. The February exception links to January in retained history. March is the current policy. Launch March's comparison first in the parallel run. |
| Duplicate cluster with a true scope difference | Exact equivalents share a canonical representative with their provenance retained. A similar rule for a different scope remains separate. A later compatible exception and a correction apply only to the cited scope. Existing user-authored relation state survives. |
| Candidate inclusion and invalid evidence | A later import pass can compare with a Memory Dream plans to archive during this import. A comparable Memory already archived at capture and a withdrawn source stay out of the pool. An unsupported or unverified result produces no link. If a selected source becomes invalid before publication, its work is withheld. |
| Historical credit and retry | Check original turn placement, same-birth-cohort exclusion, and no credit to a Memory that did not exist at the event turn. Run the same accepted comparison results with a different completion order and interrupt once at the publication boundary. Identical inputs produce the same projected links, lifecycle and eligible credit. For the effects the current writer supports, reopen and retry succeed without duplicate receipts or credit. |

Compare the meaning and provenance of the graphs against the authored expectations. List every changed link or lifecycle decision and identify its evidence. An added verified historical link is an expected difference. The bulk result must preserve the current answer supported by the source and protect the same records against invalid writes.

## Throughput and decision

1. Run the authored fixture through all three modes. Record nominations, unique pairs, classifier and verifier requests, retries, rejected or unresolved pairs, and results reused. Check that out-of-order replies do not change the fixed-pool result.
2. Time the three modes on a generated 128-Memory import on the same machine. Use nontrivial duplicate and supersession groups among unrelated Memories. Record and reuse one scripted response-delay and request-limit profile across runs. Report candidate reads and ranking time, request wait and service time, graph resolution and owner publication time, total wall time, peak working set, and settled Memories per minute. Repeat a matched run if timing variation could change the decision. Report a projection rate separately when an effect cannot be published by the current writer. Record re-evaluation calls separately from writer time.
3. Check discovery cost on generated 10,000- and 100,000-Memory pools using the same bounded sample of sources spread across each pool. Report index entries examined and body/vector reads per source as well as nominations. A candidate limit bounds model requests. Measure search work separately so a scan of the whole pool for every source cannot hide behind parallel inference.

Advance to a production design if the historical and safety cases pass and overlapping inference produces a measurable gain under the same request limit. Report how close the measured and modeled rates come to the 70-per-minute sizing reference, what still limits throughput, and whether the owner writer can express the proposed history.

## Notes

Scripted replies establish correctness and scheduling behavior. Live provider capacity and model judgment on unlabelled corpora remain unmeasured.

## Related docs

- [Current roadmap](roadmap.md#active-planning)
- [Semantic processing](../architecture/semantic-processing.md)
- [Existing native import publication fixture](../../crates/reliquary-application/src/native_import_workflow/publication_tests.rs)
- [Local performance trial conventions](local-performance-spec-2026-12-01.md)
