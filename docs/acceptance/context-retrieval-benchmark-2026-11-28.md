# Memory context retrieval benchmark on Space Rocks

Parent index: [Acceptance evidence](./INDEX.md)

## Purpose

Record whether a Context Agent can answer questions about changing project decisions more reliably when it can use the Reliquary Memory web and exact evidence alongside the raw Archive.

## Overview

The read-only Windows harness used Core `9c52f6e9` and the frozen Space Rocks REL. At Graph version 47,670 and Memory version 15,652, the fixture had 55,724 Archive turns, 4,741 eligible Memories, and 207 active `Supersedes` links. Its SHA-256 matched before and after the run.

The Context Agent used GPT-5.6 Sol. The Query Agent used GPT-5.6 Luna to filter candidate batches. Archive-only exposed lexical search over the imported Archive and exact source reads. The full tool set also exposed native Memory search and refinement, Graph traversal and inspection, and exact Memory and Echo reads. The configured test paths used lexical search.

Each arm ran once per question with the same neutral instructions, models, fixture cut, and 150-second deadline. The Context Agent chose its first lookup. Comparison of the saved first requests found identical questions, instructions, and response schemas after removing the tool descriptions and corresponding tool choices.

## Matched results

Call totals include both agents. For a timeout, the total counts calls started by the deadline.

| Question | Archive-only | Full tools |
| --- | --- | --- |
| Realtime packet budgets for input and snapshots, the datagram ceiling, and whether the 4 KB and 8 KB warning tiers remain | Timeout after 22 calls | Correct in 10 calls |
| Minimum hot-lane update rate and the action under continued pressure | Timeout after 23 calls | Correct in 5 calls |
| Initial player-data process placement and the service boundary to preserve | Correct in 17 calls | Correct in 11 calls |

The full-tool agent chose Memory search first on all three questions. It answered Hot-lane from the current Memory and the original July 26 instruction, which agree on a 15 Hz floor and parallel chunking. It used Archive search and Memory refinement on the other two questions.

## Supersession and stopping

An earlier exploratory prompt preferred Memory search when available. All three full-tool answers in that run cited a stored `Supersedes` link. The Hot-lane trace showed a newer Memory superseding an archived 20 Hz minimum. It also surfaced a still-active Memory derived from the same older message, which prompted additional source checks. Hot-lane took five calls with Archive alone and ten with the full tools in that exploratory run.

In the matched rerun, Archive-only found the correct Hot-lane rule in its first search and opened the same implementation report by round four. It then searched for a later revision until the deadline. The harness treats dates in a query as search terms. Every attempt phrased as a search after July 26 returned hits from July 26 or earlier. Rephrasing bypassed the exact-query repeat guard. This case records a failure to stop with sufficient evidence.

## Evidence files

The [published Space Rocks artifact bundle](https://github.com/Lokee86/reliquary-benchmarks/tree/main/space-rocks-context-graph-2026-11-28/) contains the questions, exploratory and matched traces, request records, and runner sources. The generated SQLite fixture and build outputs are excluded; see the bundle README.

## Related docs

- [Retrieval and confirmed-use acceptance](../retrieval-confirmed-use-acceptance-2026-11-05.md)
- [Source-time search acceptance](temporal-search-2026-11-23.md)

## Notes

Every retained Freshness score was +100 at the fixture cut. Replacing those scores with neutral values left the first Memory shortlists in the same order. The matched results show the benefit of making the Memory web and exact evidence available on these questions. The separate exploratory run shows use of stored supersession evidence. The fixture provided no score variation to measure a Freshness effect.
