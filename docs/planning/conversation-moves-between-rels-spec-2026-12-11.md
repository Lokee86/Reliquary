# Moving a conversation between RELs

Parent index: [Planning](./INDEX.md)

## Purpose

Move a closed chat and its captured knowledge from one REL to another. After a successful move, the destination owns the surviving history, subsequent turns, rewinds and deletion. Returning the chat to a previous REL reuses its retained records where they still match. General historical restoration remains separate work.

## Overview

This is a proposed Core operation with Mercury as its first caller. Mercury owns the chat, transcript, project membership and workspace. Reliquary owns the transfer, evidence visibility and recovery. A General chat and a project chat use the same operation whenever their REL owners differ.

Mercury currently seals the original capture binding into each turn fingerprint. Its worker checks that binding against the saved chat settings, and the plugin indexes one copied source by profile and session. Replacing only the settings can strand a settled copy, pending work and subsequent captures. Keep those historical fingerprints verifiable and record the authorized transition between bindings. [Mercury move proposal](https://github.com/itsflownium/mercury-hermes-rust-rewrite/pull/401) · [Capture fingerprint](https://github.com/itsflownium/mercury-hermes-rust-rewrite/blob/b134f2660d00fcf1c431d24be85b8f47cc423319/crates/engine/src/memory_capture.rs#L415-L441) · [Worker](https://github.com/itsflownium/mercury-hermes-rust-rewrite/blob/b134f2660d00fcf1c431d24be85b8f47cc423319/crates/gateway/src/memory_capture.rs#L1004-L1116) · [Source index](https://github.com/itsflownium/mercury-hermes-rust-rewrite/blob/b134f2660d00fcf1c431d24be85b8f47cc423319/crates/plugins/reliquary/src/memory.rs#L599-L648)

## Admission and receipt

Expose a single move operation on the authorized Root Instance, shared by embedded and governed callers. Accept a stable move ID, the authenticated copied conversation scope, source and destination owner IDs, and the expected active source receipt and head. Bind the request to the profile, original source principal, host session, current ownership generation and both owner history generations. Keep the initiating actor distinct from the author of captured turns. Resolve owners and evidence inside Core. [Copied-source scope](../../crates/reliquary-application/src/native_import_workflow/source_hermes.rs) · [Root entry points](../../src/native_import.rs)

Require authority to move the chat out of its current scope and publish it in the destination. Check Mercury's scoped session permissions and Reliquary's source read, export and withdrawal rights plus destination import and write rights for the affected data. Use current grants on both RELs, including any finer Archive and Echo restrictions. Recheck under the governed publication fence before committing and before disclosing the result. Preserve the source principal and registered PHY. Reject a foreign profile, changed owner generation, unrelated destination copy under the same session key, or a stale source head. [Governed publication](../architecture/governance.md) · [Permission catalog](../../crates/reliquary-governance/src/types.rs)

Return a durable receipt with the move ID, old and new owner and generation, source head, destination copy receipt and continuation head, and the digest of the transferred records. The destination head may represent an empty prefix. An authorized exact retry resumes the recorded phase or returns its receipt. Reusing an ID with different inputs conflicts. A receipt for an earlier move can prove history but cannot redirect the current route.

## REL 2.2 migration and compatibility

REL 2.2 is the first format that can contain conversation moves. New RELs default to 2.2. The upgraded Core reads and writes existing RELs at 2.1 until a move needs 2.2. PHYs stay at 2.1. Opening a file, ordinary writes, maintenance, denied requests, same-owner routing and chats without captured history never trigger migration.

**Upgrade on the first authorized move between distinct RELs.** After validating the request and settling the source head, check both mounts before writing even a hidden preparation. If both already use 2.2, proceed directly to transfer. Otherwise upgrade only the 2.1 participants. Verify space for the copies, access to any protection keys and host authorization to create copies and persist new mount bindings. If any prerequisite fails, leave both files and the chat binding alone.

1. Quiesce the participating writers in owner order. Under the move ID, persist the original bindings, versions, owner IDs, history heads and unused destination paths in the host's durable intent outside the RELs. This lets recovery start while both files still use 2.1.
2. For each 2.1 REL, create a separate 2.2 copy. Change only the logical header minor version. Preserve owner ID, stored scope, frame order and offsets, history generations, prior receipts, tombstones, dependency declarations and pending work. Do no pruning or reprocessing. Retain plain, managed-key or passphrase protection and existing key custody. Reseal protected data with fresh nonces without staging plaintext. The protection envelope has its own version.
3. Independently reopen each copy without cached state. Verify identity, the complete logical frame stream and replayed heads against the frozen original. Recheck grants and confirm neither owner head has changed. Record the verified paths and digests together in one durable decision before switching mounts. Keep originals offline as recovery copies. Invalidate old leases, checkpoints and derived caches. Reopen both active RELs as 2.2 before starting the transfer.

Before the binding decision, a failed upgrade leaves the original mounts authoritative. Once committed, block access until both mounts match the decision. Finish rebinding on restart even if only one mount switched. Never fall back to an old copy or mount two writable copies of one owner. If the move later aborts before departure, the chat remains in the upgraded source. Neither cancellation nor moving back downgrades a file.

**Reader behavior.** Carry the detected version through open, inspection, replay and maintenance. Accept REL 2.1 and 2.2 and PHY 2.1 only. Reject move records in 2.1. The [2.1 header decoder](../../crates/reliquary-container/src/lib.rs) already returns `UnsupportedVersion` for 2.2 before frame replay, even on a file with no moves. Protected files reach that check after successful unlock. Hosts must report that a newer Core is required and leave the file untouched. Never use an old checkpoint, repair, truncate or recreate the file to bypass this error. Deploy the new reader to every client that needs the REL before its first move.

## What crosses the boundary

Freeze the accepted conversation at its current head before removing access. Use the existing cascade's exact content, grounding and Episode provenance to compute what the move will retire. Copy from this verified cut in bounded batches. A tombstone never grants a new right to read a hidden body. [Source eligibility](../../crates/reliquary-owner-session/src/session/source_eligibility.rs) · [Copied-source changes](../../crates/reliquary-archive/src/archive/copied_source.rs)

| Records | Destination behavior |
| --- | --- |
| Archive and Echo | Append the surviving captured messages, ancestry, Episodes, owned attachment data and associated Echoes. Preserve host message UIDs, order, timestamps, attribution and redaction. Keep the selected branch's evidence intact. A separately owned branch keeps its own live references. Exclude removed suffixes, pruned payloads and unrelated chats. |
| Ordinary REL Memories | Append each current, transferable Memory that the move hides, including explicit saves. Preserve its body, metadata, creation time, temporal qualifiers, lifecycle state and exact citations. Map owner-local IDs and every source range to destination records. Carry Freshness at the transfer cut into the destination clock and continue decay. Keep Memories without a Freshness birth untracked. Carry existing Dream settlement forward. A move earns no Freshness boost. |
| Mixed evidence | If only part of a Memory's proof moves, withhold the affected source revision and queue local re-extraction from the eligible evidence on each side. Keep independent source revisions available. Never export another chat to complete a citation. Missing or corrupt required transfer data stops preparation. |
| Entities, graph and indexes | Resolve transferred mentions against destination Entities using existing identity rules. Preserve verifiable internal links with remapped endpoints. Rebuild derived links, search indexes and affected Communities locally. Recheck supersession and duplicate state when an endpoint stays behind. Keep uncertain identity matches unresolved. |
| Observations and Relationships | Exclude their claims, revisions, receptors, review decisions and derived Memory representations. Feed the arriving evidence into the destination's incremental Perception audit and existing receptors. Review any local claims affected by the change. |
| Personal evidence and Ego | A routed PHY Memory stays in its original PHY under its original ID. Record an authorized provenance remap to the destination receipt and exact surviving ranges, preserving the original proof. Apply it to subsequent source checks, rewinds and deletion. Withhold unresolved references until their owner can verify them. Keep private bodies, Pins, Identity and saved summaries out of the transfer. Recompute affected summary eligibility locally. |

Use a durable map from originating record and revision to destination record and revision. Reuse compatible vectors only after checking their profile and input digest. Never equate two records by wording. Keep the transfer independent of model availability. Ordinary extraction, verification and index maintenance resume through existing workers.

## Reversible move tombstones

Add a distinct, append-only move tombstone scoped to the outgoing conversation generation and its exact transferred records. It records the move ID, outgoing head, destination owner and transfer digest. Extend source eligibility so this record immediately hides the copy and cascades through dependent reads. Track the Archive versions at departure and return alongside the existing source removal version. A read at a given cut applies the move tombstones in force at that cut. Advance the visibility version on both transitions so cached results expire even on a round trip. Terminal conversation and Memory tombstones and committed rewind exclusions always take precedence. A move cannot reverse them. [Terminal Memory contract](../../crates/reliquary-memory-core/src/tests.rs) · [Deletion cascade](copied-source-deletion-cascade-spec-2026-11-24.md)

A return is a new authorized move from the current owner. Match the incoming receipt chain to the precise earlier departure, including any intermediate RELs. Append a return record identifying that departure and the surviving records it releases. Reuse retained, unchanged bodies under their original local IDs. Append new turns and changed revisions. A changed immutable body requires a new local record linked to the transferred revision. Apply intervening removals before releasing anything. Leave absent records hidden. Refresh citations and Freshness from the incoming state. The new generation fences stale appends, deliveries, background writes and old move retries, even when the owner ID matches again.

For example, A sends turns 1–3 to B. In B the user rewinds to turn 2 and writes a different third turn. On return, A reuses turns 1–2, keeps the original third turn and its unsupported Memories hidden, and appends the replacement with its own UID. The next capture extends that replacement. A subsequent delete is terminal. Only a verified departure from the current live owner can authorize a return, so a historical departure receipt cannot bring the chat back after deletion.

## Publication and recovery

Use the existing owner writers and a durable move ID across both files. Serialize conflicting operations on the conversation. Acquire multiple writer reservations in stable owner order and recheck the captured source, destination and policy at publication. Keep bulk copying and inference outside those locks.

| Durable phase | Visibility and restart behavior |
| --- | --- |
| Confirm REL 2.2 | Complete any required migration and verify both active mounts. The conversation still belongs to the source. |
| Prepare destination | Append a hidden, resumable transfer under the destination's storage protection. Seal the mapping, counts and digest. Verify every required reference before proceeding. Source stays available. A failed or cancelled preparation can be abandoned with an append-only cancellation record. |
| Commit departure | After verifying the sealed destination, append and sync the source move tombstone and bind it to that preparation. This is the decision to finish the move. Source reads stop here. If interrupted, report pending and resume from the durable proof. |
| Activate destination | Verify the matching departure and incoming manifest, then publish the destination receipt, head and mappings together. For a return, release only the matched survivors in that publication. Retry a lost acknowledgment without appending another copy. |
| Complete host update | Mercury persists the destination route and project metadata against the receipt, then releases the chat for resume. After a crash it asks Core for the same move and completes any missing host writes. |

During the gap between departure and activation, the chat can be temporarily unavailable. Keep it fenced until recovery completes. A missing mount or revoked permission leaves affected work pending for an authorized retry. Before departure an aborted move leaves the source authoritative. After departure recovery proceeds forward. Reserve the incoming identity against competing writes until activation or cancellation. A pending transfer must stay invisible through direct opens, checkpoints, historical inspection, recall, vector search and maintenance.

Replay versioned move records and the owner-local mappings from the REL, including checkpoint suffixes. Resolve historical proof against its publication cut and disclosures against current eligibility. Reject stale prepared results and old references after the move. Keep unrelated records queryable. If the destination is also an authorized parent, a search from the old project may still see the destination's copy under its own grant and citations. Preserve move proofs during verified copy and maintenance, and defer pruning or rewriting records needed for a return until the operation can preserve them.

## Reconsidering source knowledge

Loss of a citation immediately marks affected Observations, including relational Observations, as changed support. Hide affected bodies and exclude those claims from ranking, audit evidence, traversal and Ego input before serving the changed cut. Their dependents wait for upstream review. Keep independent claims available. Reuse the existing reverse dependencies and bounded review workflow. [Observation standing](../../crates/reliquary-owner-session/src/session/observations/reads.rs) · [Review](../../crates/reliquary-application/src/observation_drafts/review.rs)

Judge support by whether surviving evidence establishes the claim, its time and scope, and each required participant and role. Losing one decisive citation can invalidate a claim even if many mentions remain. One independent passage may still establish the whole claim. Source removal triggers review directly, bypassing the new-hit strength classifier.

- With no viable support or too few eligible participants, withdraw for lost support. Otherwise use eligible passages and bounded replacement lookup, synthesize when citations change and verify through the configured Decision endpoint. Withhold removed wording and passages from model inputs. Publish a verified successor with current citations, narrow the claim if warranted, or withdraw it. A transient failure leaves review pending.
- Settle upstream claims first. Recheck dependents against their own evidence and any verified successors. A changed parent citation requires explicit verification. A return can supply evidence again through normal Perception processing. It never reinstates a past conclusion automatically.
- For separately stored manual Relationship records, recheck exact evidence and participant eligibility. Withhold unsupported edges, retain their history and respect any explicit retirement. Restore visibility only when the recorded proof is valid again or an authorized revision supplies valid evidence. Preserve manual authorship. [Relationship lifecycle](../../crates/reliquary-owner-session/src/session/perception_lifecycle/relationship.rs)

## Mercury integration

Extend the closed-chat path in `catalog.session.move`. Take the conversation lock, recheck source and destination permissions, and persist a move intent with the old binding, destination and exact host revision before invoking Core. Fence resume, capture, rewind, deletion and concurrent moves until the intent resolves. Stage committed turns and apply outstanding rewinds in order before freezing the source head. A pending delete wins. An incomplete capture leaves preparation pending. For staged turns, transfer outstanding processing with its exact progress and original retention request IDs. Fence late results from the old owner and resume only unfinished stages at the destination. The move can finish while inference is offline.

Keep original capture fingerprints and receipts immutable. Use the accepted transition to validate prior admissions against their original bindings and resume from the destination head. Update the plugin's copied-source index, saved binding, catalog, workspace and prompt snapshot state under the recoverable intent. Both ordinary and governed capture must follow that receipt after restart. Route subsequent rewinds and deletion to the active copy. If both projects resolve to the same REL, record the host binding transition and preserve its capture chain without moving any records. A chat with no captured source keeps ordinary host behavior. Unavailable bound storage leaves the chat in its prior scope before commitment.

## Implementation plan and focused acceptance

Use disposable RELs, one private PHY and scripted inference. Extend the existing fixtures in this order.

| Step | Deliverable and proof |
| --- | --- |
| 1. Container and migration | Verify new REL and PHY defaults, ordinary 2.1 writes and 2.1 → 2.2 replay parity for plain and protected copies. Use the previous 2.1 reader on the originals and on 2.2 copies before and after a move. Expect rejection of 2.2 with unchanged bytes even with a stale checkpoint. Reject a move frame under a 2.1 header. [Storage](../architecture/storage.md) |
| 2. Archive and owner-session | Add hidden preparation, departure and return records with deterministic replay. Exercise A → B → A with the rewind example, repeated moves, a shared branch and a terminal delete. Compare full reopen and checkpoint replay, including denial of stale receipts. [Owner fixture](../../crates/reliquary-owner-session/src/session/checkpoint/tests_observations.rs) |
| 3. Application, Gateway and Root | Build the verified transfer and authorized resume operation. Check distinct owners, remapped Archive, Echo, Memory and PHY evidence, preserved Freshness, mixed provenance and no duplicate saves. Interrupt at each publication boundary, retry the same ID, reject conflicting input and revoke access before publication. Assert at most one visible copy throughout and exactly one on success. [Copied-source fixture](../../tests/external-consumer/tests/operational_processing/hermes_copy.rs) |
| 4. Perception and retrieval | In one evidence graph remove a redundant citation and a decisive citation. Check pending visibility and a stale delivery, then a verified successor, a withdrawal, a dependent claim and a Relationship losing a participant. Prove destination discovery uses local evidence and a return respects explicit retirement. [Retrieval fixture](../../crates/reliquary-runtime-gateway/src/instance_retrieval/tests.rs) |
| 5. Mercury | Pin the supporting Core and exercise the native Gateway with enrolled storage. Capture in A, move to B, restart after a lost acknowledgment, capture again, rewind, return and delete. Verify the catalog, source index, continuation head and direct REL reads agree. Start with two 2.1 RELs and repeat with a mixed pair. Interrupt before the binding decision and between mount switches. Verify restart chooses the correct files, upgrades each once and preserves 2.2 on return. Check denied and same-REL moves leave 2.1 unchanged. Record the tested revisions and update the public API and host documentation. [Host fixture precedent](../acceptance/copied-source-deletion-cascade-2026-11-24.md#mercury-verification) |

## Related docs

- [Observation reconsideration and dependent claims](observation-reconsideration-spec-2026-11-24.md)
- [Copied-source import contracts](../public-product-api.md#native-and-copied-source-import-contracts)
- [Owner-session authority and replay](../architecture/owner-session.md)

## Notes

General historical restoration, arbitrary untombstoning, recovery of pruned bytes and restoring deleted chats remain future work. This operation transfers one live conversation within an authorized profile.
