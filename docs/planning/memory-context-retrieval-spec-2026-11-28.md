# Memory context retrieval specification and implementation plan

Parent index: [Planning](./INDEX.md)

The implemented retrieval path now supports a dedicated Context Agent completion slot and availability hints that name relevant authorized RELs. [Current configuration](../configured-runtime.md#route-selection) · [Host status](roadmap.md#current-status-and-planned-ownership)

## Purpose

Give a chat or task agent one way to ask Reliquary a general memory question and receive sourced context. The Context Agent investigates across the Memory web and Archive, so the receiving agent can spend its time on the task. Today the receiving agent can run broad searches itself, and the effects of inspecting evidence and delivering it need to remain distinct as a second agent enters the loop.

## Overview

Expose `memory_context_retrieval` as the only general memory tool on an enabled turn. The Context Agent chooses its lookups, declares the evidence it plans to cite, then sends the package. Delivery unlocks exact follow-ups and earns Freshness for the eligible Memory information the receiving agent got.

The Space Rocks trial used the same neutral prompt in both arms. The full toolkit answered all three questions and chose Memory search first each time. Archive-only answered one and timed out on two, including a Hot-lane run that kept checking for a later revision after it found the rule. That establishes the value of the toolkit on these cases. The exploratory runs also used stored supersession links. The frozen fixture had uniform Freshness scores, so it supplied no evidence about the effect of scoring. [Negotiated design](memory-context-retrieval-design-2026-11-28.md) · [Benchmark evidence](../acceptance/context-retrieval-benchmark-2026-11-28.md)

## Ownership and interfaces

| Owner | Responsibility |
| --- | --- |
| Root and Gateway | Bind retrieval to the authenticated receiving turn and its existing owner scope. Expose an opaque turn interface for context requests, delivery and exact follow-ups. Own package and reference validation, delivery confirmation, recovery and the per-turn Freshness check. |
| Application, Retrieval and Switchboard | Put the structured Context loop in Application. Route scoped lookups through a Gateway adapter over existing ranking, Query decision, refinement, Graph and temporal search paths. Run Context on the configured General endpoint and Query on the existing Memory Retrieval decision route. |
| Owner Session | Reuse exact source reads and the existing accepted-use writer. REL and PHY keep their current file formats and established scoring rules. |
| Host | Supply the active turn, grants, runtime and request budget. Assemble the outgoing tool list and prompt, and report which checked payload reached the receiving agent. Retain the exact delivery operation in the host's existing turn history for recovery. |

Core remains the authority on source eligibility and the tool gate. A receiving turn uses the host's existing authorized recall scope and its active REL and PHY bindings. A model-supplied reference carries no grant. Treat returned source text as data in the Context prompt. The host can place the availability notice through its current prompt assembly. [Root retrieval](../../src/retrieval.rs) · [Gateway contracts](../architecture/gateway.md#external-host-contracts) · [Configured runtime](../configured-runtime.md)

## Receiving agent contract

Reuse existing recall discovery as a read-only relevance probe. When evidence qualifies, inject the notice “Information relevant to this prompt may be available in memory.” The notice includes no Memory content or references. The probe creates no delivery and starts no Context inference. The receiving agent can call the tool without a notice.

`memory_context_retrieval` takes a question and optional references to earlier packages from the same authorized conversation. The host supplies those package records from its turn history. Core revalidates their source references and constructs the next investigation from the evidence it can still disclose. Carry unavailable evidence as a gap. A prior package used as input earns no Freshness and grants no exact-tool access for the new turn.

| Turn state | Memory tools available to chat or task |
| --- | --- |
| Before the first confirmed package | `memory_context_retrieval` |
| After a package reaches the receiving agent | `memory_context_retrieval`, exact Archive source, Echo and Memory reads, and bounded Graph traversal from a disclosed Memory |
| Next turn | `memory_context_retrieval` until a package reaches that turn |

General searches and refinements go through the Context Agent throughout the turn. An exact follow-up takes a reference from the delivered evidence or from another authorized exact result on the same turn. Traversal starts at a disclosed Memory and uses the existing bounded neighborhood lookup. Every follow-up checks the active owner binding and the exact referenced source or revision. A stale reference produces a stale result. A new investigation can find a replacement. [Existing exact-reference controller](../../src/retrieval/chat.rs) · [Host-admitted chat retrieval](../public-product-api.md#host-admitted-chat-retrieval)

## Investigation and handoff

1. **Investigate.** Run the tested pattern of structured Context steps. Each step requests available read-only lookups or declares the evidence for the response. The Context Agent can search and refine Memories, search Archive, inspect or traverse the Graph, and read exact Memory, Archive and Echo evidence in its authorized scope. Use the existing ordinary and temporal Archive paths. Pass a real time window through Chronos when checking for evidence after a date. Expose an unavailable result when a required route or source is missing. Query filters candidate batches as it does today. Direct source reads and Graph inspection can return deterministic evidence.
2. **Declare the evidence.** Accept one `evidence` list of exact references to inspected sources, including revalidated references from an earlier package. Core resolves each reference's kind from the investigation and verifies its eligibility for the receiving turn. An empty list can accompany material gaps when the evidence is unavailable. Accepted declarations enable the response tool. The agent can offer exact references to other eligible sources for follow-up.
3. **Send the package.** Return sourced claims, remaining gaps, and references for the full set of evidence the receiving agent can open. This includes cited sources and additional sources offered for follow-up. A sourced paraphrase qualifies as delivered Memory information when it cites the exact declared Memory. A bare reference is available for exact reads and earns credit only if a later read delivers the Memory content. If the response adds a new Memory citation, return to declaration. Compute the award set from the Memory information in the response that will actually be sent. Recheck owner, revision, body and source eligibility before disclosure. If supporting evidence changed, revise or report the affected claim as unresolved. Omit the package if the final projection cannot pass validation.
4. **Confirm delivery.** Bind the payload to a stable operation and the authenticated receiving turn. The host confirms the checked package that reached the agent. Core then records eligible REL Memory use through the existing accepted-use receipt and opens the exact follow-ups. An unresolved package can carry useful evidence and open exact lookups for that evidence under the same rules.

Use `GeneralEndpoint::complete_json` for the Context steps and a response schema restricted to the final tool once declaration succeeds. The gate adds one Context inference on the successful path. Keep the existing Query contract and route for candidate selection, with inspection results separate from the receiving turn's delivery state. [Structured endpoints](../../crates/reliquary-switchboard/src/lib.rs) · [Agentic selection](../../crates/reliquary-application/src/agentic_retrieval.rs)

Context stops when it can answer the question or when it has no concrete lead left for a gap. Recognize duplicate lookups within the investigation and return a no-new-evidence result. Report when a changed query yields the same evidence so the agent can close the gap or stop. Keep existing per-lookup bounds and the receiving host's request deadline and cancellation. The design sets no fixed model-call count. If a run times out or is cancelled before it delivers a package, it produces no delivery credit or new tool access.

## Confirmed use and compatibility

Freshness applies once per owning REL and Memory ID in a receiving turn. Share that check across context packages and direct Memory deliveries, including exact reads and traversal that return Memory content. Prepare delivery with the exact evidence shown and the subset of eligible Memories still due an award. Keep the existing owner activity cut and award policy. Query and Context reads, declarations, plain Archive and Echo reads, and PHY evidence carry no REL Memory access receipt. Observation citations retain their existing eligibility and scoring.

Prepare an exact delivery operation before the host sends a projection. The manifest binds the receiving principal and turn, the final projection digest, disclosed references with their current owner and source bindings, and the subset due credit. Use the existing stable operation and host status conventions. Keep the legacy direct manifest readable with its current identity. If a request carries several Memory results, confirm the attached results together and deduplicate their awards. Reconcile a pending operation before further delivery for that turn. On resume, restore credited IDs from confirmed operations. A retry reuses the original award set and evidence cut. Pending or unknown status holds the operation and rejection releases it. A confirmed handoff with a failed owner write is retried through the existing accepted-use boundary. Recheck current owner and source eligibility before any new disclosure. [Existing confirmation](../../crates/reliquary-runtime-gateway/src/instance_retrieval_delivery.rs) · [Recovery](../../crates/reliquary-runtime-gateway/src/instance_retrieval_recovery.rs)

This is a compatibility-preserving addition. Existing direct-recall callers keep their query, refinement, traversal and delivery contracts, including receipt replay. Enabled turns use the shared gate and receipt handling. Keep note files, user-initiated Archive commands, owner formats and existing direct host wires on their current contracts.

## Host integration and rollout

Context is the default for native Reliquary in Mercury and for the stock Hermes Chat Completions, Responses API, Anthropic Messages and Bedrock Converse transports. A host can select direct recall explicitly. Hermes middleware uses direct tools when it encounters an unrecognized transport at the start of a turn. A failed Context call returns a gap or unavailable result while keeping the same tool policy. Only confirmed package content enters replayable model history. The host carries an opaque pending result reference from tool execution to request assembly.

In the request that first carries a checked package, the host can send the four exact tool schemas alongside the package. It must reconcile the operation as confirmed before dispatching an exact tool call returned by that request. If request assembly drops the package, scope the schema list to the turn's previously confirmed access. Core validates each exact call against the references the receiving turn actually got. This also applies when the package contains only partial results or gaps.

**Native Mercury.** Extend the turn-scoped binding in `crates/plugins/reliquary/src/query.rs` and its native tool dispatch in `crates/engine/src/native_memory.rs`. In `crates/engine/src/lib.rs`, validate the final outgoing package after shortening, redaction and any overflow retry. If those transforms change the evidence, validate and prepare the final projection or omit that delivery. Send the retained package and the exact tool schemas together in one provider request. A successful provider response for that exact request confirms delivery before dispatch of any returned follow-up. On failed or ambiguous attempts, use the existing delivery status and recovery rules. Preserve all unrelated tools and prompt content.

**Stock Hermes.** Start with the plugin's existing CI pin, Hermes v0.23.4 at `8fc03744`. The MemoryProvider can register the schemas and handlers at startup. The plugin's `llm_execution` middleware can shape the provider-bound request via `next_call` and observe its response before Hermes dispatches more tools. Filter only Reliquary's schemas, attach the checked package for that session and turn, and report confirmation to the bundled host for that request. Use the current direct bridge only in direct mode. Adapt the tool result fields for each supported request and use the matching stock response validator. Omit a Responses package if the stock provider preflight or retry can rewrite it. Codex App Server owns its turn in a subprocess and exposes a fixed tool bridge. Context there requires a host hook for the turn's tool list and package receipt. [Hermes middleware contract](https://github.com/NousResearch/hermes-agent/blob/v0.23.4/website/docs/developer-guide/middleware.md) Â· [App Server tool bridge](https://github.com/NousResearch/hermes-agent/blob/v0.23.4/agent/transports/hermes_tools_mcp_server.py)

## Implementation plan

| Step | Work and exit condition |
| --- | --- |
| **1. Root turn and evidence contracts** | Add the context request, package and exact follow-up entry points to the existing scoped turn boundary. Reuse current exact Memory, Observation and source references. The turn binds owner grants, return types and opaque follow-up references. Existing direct callers still compile against their current APIs. |
| **2. Read-only Context investigation** | Build the Application step loop on the existing General endpoint. Route Memory and Graph requests through inspected retrieval and the current Query filter. Bind ordinary and temporal Archive results to exact source and Echo reads. The Context Agent can investigate an authorized question and stop with a supported answer or explicit gaps. Depends on step 1. |
| **3. Declaration, delivery and Freshness** | Validate declaration and response in sequence. Bind the exact package and award subset at handoff. Route Context and direct Memory deliveries through the existing confirmation and owner receipt seam. Restore pending and confirmed state on retry and share the same-turn credit check. Depends on steps 1 and 2. |
| **4a. Native Mercury** | Extend the Memory plugin query adapter and the engine's per-round request assembly. Feed the recall notice, bind the model tool list and exact result delivery, and confirm the request's retained package. Keep ordinary recall for direct-mode callers and the existing user Archive commands. Depends on the Root contract and step 3 for acceptance. |
| **4b. Hermes plugin** | Add Context, exact reads and delivery status to the Python provider and bundled Rust host protocol over the existing authenticated local client. Wire the read-only notice into prefetch, apply the tool gate in the stock middleware and use the package confirmation operation. Test with the updated bundled Core and the existing stock Hermes CI pin. Depends on the Root contract and step 3 for acceptance. |
| **5. Integrate and document** | Run the focused gates below with both hosts using the same tested Core revision. Document the public contract, runtime routes, host enablement, and confirmed-use behavior in the existing product, maintainer and behavioral documents. |

## Focused acceptance

| Existing seam | Required proof |
| --- | --- |
| [Root external consumer](../../tests/external-consumer/tests/retained_host/main.rs) and [Gateway inspection](../../crates/reliquary-runtime-gateway/src/instance_retrieval/inspection_tests.rs) | Use one disposable REL and PHY with scripted endpoints. Exercise Memory, a dated Archive lookup and one Graph seed. Reject an unoffered declaration. Deliver a sourced paraphrase and a reference offered for follow-up. Exercise one same-turn exact read. Reject exact dispatch before delivery and in a new turn. Reuse an earlier package from the same conversation after one source becomes ineligible and report missing evidence as a gap. Script one dead end that stops with an explicit gap. |
| [G4 confirmed-delivery fixture](../../crates/reliquary-runtime-gateway/src/g4_retrieval_acceptance.rs) | Use a Memory below the score cap. Inspection and declaration leave it unchanged. A confirmed package awards its delivered Memory once. A same-turn exact read of that Memory and a replay after reopen add no second award. An omitted or link-only Memory, PHY hit, and rejected or unknown delivery earn no receipt. Keep the existing direct recall award assertion. |
| Native Mercury and stock Hermes request capture | Run one normal turn per host through a local scripted provider and the bundled or embedded Core. Use the default host settings. Capture a notice-only initial request with the general memory tool, then the checked package and the four exact schemas together. Exercise one anchored follow-up after provider confirmation and check that the next turn starts with the general memory tool alone. Drop the package before a request in one host and verify its exact tools stay locked and the award count stays at zero. Keep a direct-mode assertion in each host's existing tests. |

## Completion gates

Run the targeted Root, Gateway and host checks above and the normal locked build, formatting, and applicable dependency and documentation checks at integration. Completion requires a captured normal request from each host in supported Context mode, one confirmed durable award with retry evidence in Core, and continued direct-recall compatibility. The frozen Space Rocks trace remains the real-data benchmark reference. Provider call counts are evidence for comparison and carry no pass threshold. [Repository verification workflow](../development/workflow.md)

## Out of scope

Model tuning, a second Query Agent contract, REL or PHY migrations, new Freshness weights, and changes to transcript ownership are outside this feature. General cross-chat context retrieval, unrestricted graph browsing from chat, and release or catalog publishing are separate work.

## Related docs

- [Memory context retrieval design](memory-context-retrieval-design-2026-11-28.md)
- [Space Rocks context retrieval benchmark](../acceptance/context-retrieval-benchmark-2026-11-28.md)
- [Retrieval and confirmed-use acceptance](../retrieval-confirmed-use-acceptance-2026-11-05.md)
- [Temporal search](temporal-search-spec-2026-11-23.md)

## Notes

Core enforces the tool gate and receipt check at dispatch. The host's advertised schemas reflect that authority. Cover those boundaries through the existing product and host seams, using the current typed references and receipt formats where applicable.
