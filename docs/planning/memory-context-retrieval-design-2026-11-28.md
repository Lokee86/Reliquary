# Memory context retrieval design

Parent index: [Planning](./INDEX.md)

## Purpose

Define how `memory_context_retrieval` hands evidence to a chat or task agent and how that handoff affects Freshness.

## Overview

The existing recall signal can tell the chat or task agent that relevant information may be available. It can call `memory_context_retrieval` with a question. The Context Agent investigates using the authorized Reliquary read tools, and the Query Agent filters search candidates for relevance.

When Context retrieval is enabled, offer it as the initial memory tool. A delivered context package opens exact Memory, source, and Echo follow-ups against its evidence for the rest of the turn. A subsequent context request can include earlier packages to close gaps. The Context Agent's lookups and use of earlier packages run through the read-only retrieval path. [Benchmark evidence](../acceptance/context-retrieval-benchmark-2026-11-28.md)

## Context package handoff

1. **Declare the Memories.** The Context Agent submits the exact Memory references that supply information in its planned package. Core checks the references against the evidence available to the investigation and the receiving turn's owner grants. A package based on Archive or Echo can declare an empty list. An accepted declaration unlocks the response tool for that investigation.
2. **Send the package.** The Context Agent delivers its answer with the sources supporting the information it passed along. A fact summarized from a declared Memory qualifies when the delivered package attributes that fact to the exact Memory. Links offered for later inspection are available as follow-ups. A newly included Memory requires an updated declaration. If the response omits a declared Memory, the receipt covers the evidence that actually reached the receiving agent.

Core rechecks the exact owner, Memory revision, and body at handoff. Freshness applies through the existing accepted-use receipt after the host confirms that the chat or task agent received the package. A declaration, an internal lookup, and an unopened link carry no access award. [Confirmed-use contract](../retrieval-confirmed-use-acceptance-2026-11-05.md)

## Direct recall and Freshness

Use the same Query Agent relevance decision in both paths. The trusted caller binds retrieval to the receiving agent. Core routes a lookup for the Context Agent to inspection and keeps its approved evidence separate from the chat turn's delivered Memories. An existing direct chat or task caller still gets ordinary query, refinement, and traversal, with the ordinary award on confirmed delivery of eligible REL Memories. An exact follow-up that delivers Memory content to chat uses that same confirmation path. [Agentic selection](../../crates/reliquary-application/src/agentic_retrieval.rs) · [Host-admitted chat retrieval](../public-product-api.md#host-admitted-chat-retrieval)

Share the set of credited Memories across packages and direct reads within the receiving turn. Deduplicate by owning REL and Memory ID, while retaining the exact revision and body as delivery evidence. Reuse the owner's current access award and the existing receipt retry rules. Archive, Echo, and PHY evidence carry no REL Memory access award.

## Related docs

- [Space Rocks benchmark](../acceptance/context-retrieval-benchmark-2026-11-28.md)
- [Gateway confirmed delivery](../../crates/reliquary-runtime-gateway/src/instance_retrieval_delivery.rs)
- [Planning roadmap](roadmap.md)

## Notes

The gated declaration and response add one Context model call on the successful path. Freshness acceptance should cover an internal lookup and declaration, a confirmed package and retry, and direct recall that still earns the ordinary award.
