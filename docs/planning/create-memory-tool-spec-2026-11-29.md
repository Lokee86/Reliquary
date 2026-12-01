# Explicit Memory creation tool

Parent index: [Planning](./INDEX.md)

Core implements this tool. It shipped in Hermes v0.3.6 and merged in Mercury. [Current API](../public-product-api.md#explicit-memory-requests) · [Host status](roadmap.md#current-status-and-planned-ownership)

## Purpose

Let the user ask Reliquary to remember something in the current chat and confirm when a grounded Memory has been saved.

## Overview

Ordinary capture sends settled Episodes through Insomnia. It can retain explicit requests in the conversation, but chat has no operation that moves an Episode up the queue and confirms the result. The original design supplies both behaviors. Core already encodes `EpisodeBoundary::CreateMemory` and `InsomniaPriority::ImmediateLive`. The hosted copy path currently finalizes and queues its Episodes as imports. [Original retention plan](https://github.com/Lokee86/Reliquary/blob/399dd879783b7edb34ee93a50b974297b3e1c994/docs/insomnia-explicit-memory-commit-plan.md) · [Archive boundary](../../crates/reliquary-archive/src/model.rs) · [Insomnia work](../../crates/reliquary-insomnia-store/src/store.rs) · [Copied Episode writer](../../crates/reliquary-owner-session/src/session/native_import_writer.rs)

## Tool and result

Expose `create_memory` with an empty argument object on an eligible live REL chat turn. The assistant uses it once when the user explicitly asks to remember information. “Remember that” can refer to an earlier statement the user adopts. Normal Insomnia processing still handles explicit retention language when the tool is unused.

The host supplies the authenticated originating user turn and its admitted write binding. Insomnia determines the wording, category, provenance and owner using its existing contract. Source and owner selection come from the host binding. Expose the tool independently of the per-turn retrieval unlock. The Inspector continues to use its checked user-origin authoring API. [Memory authoring](../public-product-api.md#checked-user-origin-memory-mutations) · [Insomnia authority checks](../../crates/reliquary-insomnia/src/candidate_policy.rs)

| Result | When the host can show it |
| --- | --- |
| `pending_source` | The host durably recorded the request against the active turn and is waiting for the authoritative Archive turn. |
| `queued` | Core has durably bound the admitted Archive turn and Episode to the request. Insomnia work is pending or running. |
| `saved` | The accepted completion verifies a committed Memory that retains the requested information and cites the initiating turn as authority. This state confirms a save. |
| `held` | An existing retry or reconciliation condition is blocking processing. The same request can resume. |
| `unresolved` | Valid processing found no grounded Memory for the requested information. |
| `unavailable` | The request cannot be admitted, its source cannot be recovered, or its result is no longer available under the current grant and source standing. Return a bounded reason code. |

Return an opaque request ID after durable admission. Use the existing source or work status surface to read its latest authorized outcome. The live call returns promptly so the host can commit the chat turn. The assistant reports pending work as pending. Later status comes from the worker receipt and takes no further chat model calls. Creation and status reads confer no retrieval Freshness award.

## Source admission and Episode scheduling

The Root host interface admits the request alongside the trusted native turn or on copied-source staging. It also exposes a grant-checked status lookup by request ID. Gateway validates the admitted turn binding. Application plans the Archive boundary and passes the requirement to Insomnia. Owner-session commits the Episode, work and completion through the existing writers.

1. **Bind at invocation.** Derive one stable ID from the authenticated host turn admission and its scope. Bind the principal, session, accepted REL and history generation, and eligible PHY route. A retry returns the same request. Changed owner, branch or turn evidence cannot replace its binding.
2. **Resolve the exact source.** For a native Archive turn, recheck the committed node, ancestry and author. For Hermes or Mercury, carry the intent with the existing live capture and map the exact completed user message through the authorized source receipt to its Archive node. A repeated prompt in another turn has a different identity. Freeze the intent with the copied snapshot on staging. Replaying the same snapshot with different intent metadata is a conflict.
3. **Finalize through the anchor.** Close the uncovered ancestry through the user node with `CreateMemory`. Earlier finalized Episodes keep their IDs. The remaining suffix belongs to the next Episode under normal policy. Give the requested Episode `ImmediateLive` priority. Copied capture keeps its existing epoch, predecessor, source mapping and removal checks. Select the first eligible work under those constraints. [Native finalizer](../../crates/reliquary-application/src/conversation_workflow.rs) · [Source Episode validation](../../crates/reliquary-application/src/native_import_workflow/source_episodes.rs) · [Import claim](../../crates/reliquary-owner-session/src/session/native_import_work.rs)
4. **Reuse existing coverage.** If an Episode already includes the anchor, attach the request without overlapping or rewriting that range. Promote claimable work. Keep an active lease and evaluate its result. Reuse a completed result only if the receipt has the required witness. A completed Episode without that proof leaves the request unresolved.

## Insomnia and publication

- Application passes the exact required node into the configured Insomnia route. Reuse existing retention authority, verification and bounded evidence expansion. Distinguish adopted text from grounding. The accepted candidate must cover the user's explicit request. A different proposition in the same turn cannot satisfy it. Reuse the ordinary model sequence. [Extraction](../../crates/reliquary-application/src/native_insomnia.rs) · [Worker](../../crates/reliquary-runtime-gateway/src/insomnia_worker/processing.rs)
- Before confirming a save, verify that at least one canonical result preserves the initiating turn's exact provenance. A deduplication or supersession result can satisfy the request when its surviving revision preserves that evidence. Record the outcome in the grouped Insomnia completion. A save binds the request, Episode and admitted node to the accepted Memory owner, ID and revision. For a PHY result, wait for the existing routed receipt and REL completion. Retry the same exact publication after interruption. [Accepted ingest](../../crates/reliquary-application/src/ingest_publication.rs) · [Routed publication](../../crates/reliquary-runtime-gateway/src/instance_routing.rs) · [Grouped completion](../../crates/reliquary-owner-session/src/records/insomnia_completion.rs)
- Apply the existing retry or hold policy to provider and publication failures. A valid ordinary completion can settle the source while the explicit request finishes unresolved. Before publishing and before serving a result, recheck the bound grants, source standing and route. Project information follows the chat's admitted REL, including a bot chat's primary REL. Personal information requires verified user attribution and an eligible bound PHY. Source deletion and rewind fence publication and later status. [Source changes](../public-product-api.md#native-and-copied-source-import-contracts) · [Grants](../public-product-api.md#getting-started)

## Host integration and rollout

- **Hermes.** Use the MemoryProvider tool seam and signed copied-source path. With the live-capture contract, join the outbox intent to the host's completed-turn witness. On stock Hermes, bind the authenticated viewer admission from `pre_llm_call` and the corresponding `tool_execution` call. The intent in the outbox must match the exact committed user row and tool receipt from the privacy-filtered `sync_turn` callback. A delayed callback still resolves the original turn. Committed rewinds use the existing source fence. Eligible local turns can use either path. App Server turns omit the tool. [Hermes stock host audit](https://github.com/Lokee86/reliquary-hermes/blob/main/docs/host-audit.md#source-identity-and-copy-limitations)
- **Mercury.** Bind the native tool to the Gateway's ordinary chat admission ID and generation. Persist the intent on that admission before acknowledging it, and carry it into the committed capture marker. Stage the exact committed turn with the existing Reliquary plugin. Use the native Memory tool setting and the existing source processing status. [Gateway capture](https://github.com/itsflownium/mercury-hermes-rust-rewrite/blob/c9b13f7311caa7673c0bad5c2e852ff588ce7b32/crates/gateway/src/memory_capture.rs) · [Native tool dispatch](https://github.com/itsflownium/mercury-hermes-rust-rewrite/blob/c9b13f7311caa7673c0bad5c2e852ff588ce7b32/crates/engine/src/lib.rs)
- **Storage.** Keep REL/PHY 2.1 headers and the Archive Episode encoding. Use versioned extensions of the existing Insomnia work and completion records for the request binding and terminal outcome. Old records decode without an explicit requirement. A migrated `CreateMemory` boundary or immediate priority alone confers no new requirement. Include the new fields in replay, checkpoint and verified-copy proof. History transforms that cannot preserve the proof refuse the operation. Ship the compatible reader in each host before enabling these writes. An older reader may reject files containing the new work records. [Owner replay](../architecture/owner-session.md)

## Implementation plan

| Order | Change | Exit condition |
| --- | --- | --- |
| 1 | Core source admission and queue | Native and copied captures bind the exact turn, finalize through it and queue the same durable requirement. |
| 2 | Core publication and status | Insomnia verifies the requested evidence and persists the binding and outcome. Reopen and retry return the same authorized result. |
| 3 | Host tools | Hermes and Mercury bind the tool to ordinary chat admission, persist the intent and submit it through normal capture. Enable only after each host has the compatible Core. |
| 4 | Acceptance and documentation | Verify the focused paths below and update the public API, compatibility note and both host tool guides. |

## Focused acceptance

1. **Core Episode and worker.** Exercise native and copied admission with the existing scripted worker on disposable owners. Check the exact cut, immediate priority, an earlier referent, correct retained provenance and the first turn of the next Episode. Check an unrelated or zero-result outcome and ordinary old-format Episode behavior. [Worker fixture](../../crates/reliquary-runtime-gateway/src/insomnia_worker/tests.rs)
2. **Core recovery and authority.** Repeat a request across restart before completion and verify one accepted result with the same ID. Cover a routed personal save with exact attribution and one source withdrawal before completion. [Copied-source fixture](../../tests/external-consumer/tests/operational_processing/hermes_copy.rs)
3. **One ordinary chat per integration.** Have the loopback model call the tool. It returns pending, normal capture commits, and a fresh instance reads the saved Memory and exact source. In Hermes, exercise both live-capture and unmodified stock builds. On stock, verify that repeating a prompt binds a distinct saved source and rewinding the second turn preserves the earlier receipt. In Mercury, use native Gateway capture. Exercise late completion against a repeated prompt to catch wrong-turn correlation. [Hermes fixture](https://github.com/Lokee86/reliquary-hermes/blob/main/tests/test_automatic_phy_memory.py) · [Mercury fixture](https://github.com/itsflownium/mercury-hermes-rust-rewrite/blob/c9b13f7311caa7673c0bad5c2e852ff588ce7b32/crates/gateway/tests/websocket.rs)

## Completion gate

A normal eligible chat can request a save and recover its exact authorized outcome. A restart or repeated call produces one durable effect. Run the focused cases, locked checks for the changed packages and integrations, and the affected documentation checks. [Development workflow](../development/workflow.md)

## Related docs

- [Roadmap](roadmap.md)
- [Semantic processing](../architecture/semantic-processing.md)
- [Operator workflow](../operator-workflow.md)

## Notes

The first release covers explicit live user requests. Autonomous retention, new capture permissions and bulk or historical retention remain separate choices.
