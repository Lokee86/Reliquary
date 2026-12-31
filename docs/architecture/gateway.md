# Gateway and host lifecycle

Parent index: [Reliquary architecture](./INDEX.md)

## Purpose

Describe runtime owner mounting, principal-scoped access, worker lifecycle, durable conversation operations, and the integration contract with a trusted external host.

## Overview

`reliquary-runtime-gateway` is the runtime boundary between callers/hosts and product workflows. It mounts owner sessions, binds authenticated principals to owner grants, creates scoped `Instance` handles, starts and supervises owner workers, and coordinates queue, generation, retrieval, processing, and delivery operations. An `Instance` carries immutable grant/binding context; mutable store handles remain inside Gateway-owned workers and owner-session.

Gateway does not own physical/semantic store encoding, Application publication policy, provider credentials or model selection, or a deployed service process. The external integration is a Rust trait contract consumed by a host application; Reliquary does not claim to implement the host transport or process deployment.

## State and lifecycle

Mount admission checks owner identity and REL/PHY kind before registering an owner. Principal grants scope Instance methods, including the read-only `has_active_vectors` summary used by hosts to bind non-secret metadata before inference-backed writes. Callers cannot reuse an Instance's prepared retrieval or generation subscription across another owner, principal, stream, or Gateway binding. Worker queues serialize mutations for each mounted owner and shut down with the Gateway lifecycle.

A trusted integration can opt into shared PHY admission for multiple profiles. Each operation uses the owner-session lease for its verified read or write. Gateway keeps the admitted owner and history generation, and each profile's credentials and active-owner binding still govern access. A host drains operations and workers before detaching its mount.

A leased REL writer can restore a verified owner-session checkpoint during the mount. Gateway gives the owner session an opportunity to refresh derived state at its serialized writer boundary. The existing principal, owner, and cut checks continue to govern reads from preserved history.

A direct Memory summary read uses the mounted REL or PHY covered by the Instance's read grant. Application checks the requested cut, and Gateway rechecks the credential before returning the summary.

For Community recompute, Gateway captures owned input under the REL read and releases the lock for calculation. Apply reacquires the mounted writer and rechecks the credential before the owner session validates the captured versions and commits.

An Entity identity comparison can start from automatic discovery or an explicitly selected pair. Root requires `ManageRel` on the recording REL and separate read access to the peer. Gateway rechecks both owner grants against the active Instance and captures both mounted sessions. Evaluation runs outside the owner locks. Before publication it rechecks credentials, mount identity, captured cuts and the expected predecessor; only the recording REL writer appends the receipt. Inspection also requires both read grants and classifies the selected receipt against the observed evidence.

Gateway prepares an encrypted REL mount before taking the registry lock for installation. A trusted local host can unlock a portable REL for a read or write lease. The service uses its custody key for a registered encrypted REL. Reads of other owners can use the registry during preparation.

The identity worker admits pairs of mounted RELs only when one live Instance can manage a writable recording owner and read the other owner. It builds an in-memory index from pages of 32 Entities per owner and scans eight local index rows at a time. An index is reused for a particular mount and evidence cut. Changing either invalidates the index and subsequent work rechecks both versions. Eligible owner pairs take turns. Automatic publication prefers the lower owner ID when both directions are writable and checks both directions for an existing receipt under the same two owner locks. This also prevents a foreground comparison in the other direction from being duplicated by discovery.

Core automatically revisits recorded pairs in bounded batches while an authenticated Instance can manage the recording REL and read the peer. The grants must belong to the same active Instance. Reopening the workspace under those grants resumes reconsideration from the stored receipts. Foreground and automatic comparisons use the same Gateway inference binding and publication checks. Replacing the binding invalidates an in-flight response from the old endpoint. A missing endpoint leaves model-dependent work pending. The scheduler backs off after transport failures and waits for a change before resubmitting evidence that produced an invalid judgment.

The trusted host's separation control binds a five-minute review to the authenticated operator session, the directional pair, both mounts, and the expected separation head. Confirm reviews also bind the currently applicable evaluator receipt, route binding, and exact endpoint revisions. Undo reviews bind the current confirmation and can proceed after an endpoint retires. The runtime rechecks both REL grants under the credential publication fence while the pair mounts are pinned and their writer locks are held in owner order. Commit revalidates the review without invoking inference and appends only to the recording REL. Authorized retries return the original durable action. Inspection keeps the evaluator and operator decisions visible together and applies a confirmation only when both endpoints remain active and their retained histories establish continuity. Both read grants cover the receipts, event history, and operator audit details.

The Archive embedding operation admits an explicitly named staged import under the mounted REL operator grant.
Gateway prepares the Archive cut and publishes through the same owner writer as ordinary Archive embedding.
Provider calls run outside the writer lock. Publication rechecks the grant, open import epoch, and Archive cut.

Archive vector search captures the mounted REL's active generation, packed matrix, and fragment mapping under a single authorized read. The retained view can finish scoring after the writer moves to a newer generation. Hybrid search uses active Archive profiles for query embedding selection and captures lexical evidence with the matrix. Inference and ranking run outside the owner writer lock. Archive index publication captures from an authorized writer, prepares the record outside the lock, then obtains the writer again to recheck authorization and publish. Gateway checks the REL grant and credential again before returning search hits from the captured source cut.

Agentic temporal search binds its window to the query generation and includes it in the prepared delivery manifest. Recovery restores it with the associated frontier. If a newer query is active, recovery reconciles confirmed delivery IDs into that query and preserves its current window.

The hosted source-processing control journal binds one profile and principal to a mounted REL history. Before exposing a cut or requeuing an Episode, Gateway checks the writer and any recorded PHY destination. Owner-session validates the accepted import source and exact held revision under the REL writer lease. Recovery uses the next exact Pending revision to recognize a committed retry after a lost reply. The host serializes control requests, recovery and dispatch, and checks current source fences outside the writer lock. [Control API](../public-product-api.md#hosted-source-processing-controls)

Gateway stages a live copied-source PHY binding only through an Instance with operating grants for both owners. Processing checks the destination against the Archive receipt before claiming work and again under the routed publication boundary. It synchronizes the final publication and PHY Dream settlement with credential revocation. Automatic processing completes only after each accepted PHY Memory has completed its first Dream pass. The provider's independent read grant supports recall from the PHY.

For a governed processing Instance, Root binds a profile publication callback before starting the existing worker. The callback holds the service write lock, checks current policy and executes the bounded writer operation. A routed publication shares one check across its REL and PHY writers. Provider calls and inference proposal preparation stay outside the profile fence. [Governed copied-source processing](governance.md#copied-source-processing)

Governed terminal Memory prune prepares a verified candidate in the source's protection mode from the mounted lease. The service keeps the owner write lock across preparation and publishes the separate artifact only after a fresh Prune Memory check.

For a copied Hermes range, Gateway checks the authenticated REL grant and the copy's principal before reading source receipts, Archive rows and attached Echo. The read uses the requested Archive version and exact ancestry. The Root chat controller also checks the current inspection cut and records which references the host disclosed in the turn.

Gateway passes committed transcript removals through the existing owner writer admission. Its bounded current-head UID lookup lets a host identify the copied portion of a committed rewind. Retrieval preparation, disclosure and historical recovery recheck durable removal eligibility. A previously accepted delivery receipt can still support accounting. A stale handoff cannot expose changed source bodies.

Conversation submission state lives in a Gateway-owned append/replay journal, separate from REL semantic storage. The flow captures a submission, arbitrates finalize/cancel, commits the accepted turn through the mounted REL writer, and records an Archive receipt. A host handoff has a stable operation id and payload digest. Gateway syncs a handoff intent before calling the host; after an ambiguous result or restart, it queries host status and reconciles instead of blindly issuing the operation again. Generation delivery/checkpoints and memory-delivery intents are similarly tracked with stable identities and bounded replay surfaces.

A trusted path mount prepares the owner state under its file lease and checks the requested kind and any expected ID before publishing it. The Root registry and the runtime mount update together after preparation. A quiesced reopen checks the registered owner on the actual new handle.

Trusted host control releases a read-only PHY under the same mount guard as quiescence. Callers drain owner operations and update their admission grants at the host boundary.

Gateway coordinates REL dependency edits with mount changes under one topology guard. It validates each proposed reachable graph and resolves context in dependency-first order with an explicit read grant at each traversed owner. The prepared context carries weak mount bindings, the declaration generations and synthesis cuts. Gateway rechecks those bindings on delivery and finalization. The memory availability probe uses the same topology guard and grant checks to bind the union of the host's connected RELs and their granted parents for a read-only query. Token counting and inference run after the locks are released.

An enrolled agent's harness supplies its dedicated primary REL and selects the current project from its declared dependencies. Ego, Context discovery and ordinary recall follow the selected granted branch. The Direct controller ranks current project Memories and Observations with the primary REL and active PHY, and checks exact project evidence before disclosure or recovery. Project sources retain their own provenance and stay read-only in the agent's receiving turn. At Ego assembly the harness can exclude PHY Identity before it is read for the package or counted. The same grants govern Pins and summaries.

Authentication with `ManageRel` admits Perception work for that owner's writable REL. The lifecycle takes one owner-worker lease per poll and binds the credential, mount and configured routes. It performs provider work outside the writer lock and validates the same binding before publication. A progress record retains separate cursors for routine discovery, older samples and evidence that settles between audits. The initial discovery cursor advances across the eligible web in batches of up to 125 Memories. An accepted batch can hand off Ego topics with Memory references and Perception proposals with sources for Application to synthesize. Optional lexical and
graph requests recheck the same REL owner grant and capture before returning evidence.

The active writable PHY admits a managed Perception worker through its host binding and `OperatePhylactery` grant. Bootstrap and related native cursors use frozen PHY cuts. The worker also follows current Graph, Entity and Observation changes and checks new evidence ahead of the next five-Memory audit. Ego and Perception share discovery when both cover the same cut and route. A successful Perception list is retained in the owner's audit progress while Ego retains its accepted batches in protected profile storage. A missing list can be retried independently. [Active PHY worker](../../crates/reliquary-runtime-gateway/src/instance_perception/phy.rs)

Shared REL Ego discovery records accepted topics and empty accepted batches in each eligible profile's local pending-work database before advancing the Ego list. The profile supplies an explicit writable PHY and independently authorized REL scope. Perception can accept its list and continue its review and contribution work when that handoff is pending. The Ego worker can seal a shared logical run after the durable REL cursor closes it. [Shared handoff](../../crates/reliquary-runtime-gateway/src/ego_audit_handoff.rs)

The Perception worker advances one bounded page of missing claim embeddings per eligible poll. Gateway admits current claims into the same retrieval cut and ranking as Memories, then returns typed Observation citations and rechecks exact current standing at delivery. Confirmed delivery recovery reads its earlier accepted manifest and provenance. [Managed Perception worker](../../crates/reliquary-runtime-gateway/src/instance_perception.rs)

Trusted hosts can call `Gateway::set_perception_owner_guard` to require host evidence such as a current embedding binding for each owner. Managed REL and active PHY workers check the guard before work and at the route publication fence. Active PHY also checks it before each inference call. Audit coordination uses the same eligibility. The guard survives route suspension and replacement, and owner grants and mount checks still apply.

Ego's managed worker uses the PHY owner lease. It resumes a destination-specific REL bootstrap when prior shared coverage has no durable Ego handoff. It accepts closed shared REL runs and schedules private PHY refreshes through their own captured cursor. Without a matching authorized Perception worker on the source mount, Ego audits the REL after 25 additional settlements. Its independent cursor pages the settled and changed Memories from the last completed summary cut. A returning shared worker takes priority over unfinished independent work. It releases owner locks during inference, holds source and destination fences at publication, and retires accepted work after the completion record is durable. A malformed REL verification reply retains a content-free diagnostic category (provider structured response, native schema, check count, check binding, invalid check, or replacement validation) and durable attempt count. Exhaustion parks that owner without altering accepted evidence or blocking the other owner workers; an explicit scoped retry reopens only its failure budget. [Mounted Ego worker](../../crates/reliquary-runtime-gateway/src/instance_ego/worker.rs)

## External host contracts

Standalone MCP uses the authorized Context inspection and exact evidence paths alongside the hosted delivery controller. Local mounts use the ordinary owner grants, including for portable RELs. Governed mounts use the service, with a fresh policy check at result publication and at each requested mutation. Standalone Memory writes use the checked owner publication path for the selected REL or active PHY. [Standalone tool operations](../public-product-api.md#standalone-tool-operations)

The public `TrustedHostAdapter` contract supplies configured capabilities, authenticated `connect`, declared per-capability queue guarantees, reconciliation, stable-id handoff/status/cancel, and optional confirmed memory delivery/status. `HostQueueGuarantees::complete` requires durable acceptance, stable submission IDs, linearizable cancel/dequeue, queryable operation status, and idempotent handoff before Gateway treats the capability as executable. Host-reported capability declarations are not proof that an adapter honors them; production host conformance requires independent integration verification.

Typed retrieval delivery distinguishes a newly completed exact operation from a replay. Observation-only delivery confirms consumption through the trusted host and advances the turn frontier without a Memory-use receipt. Mixed delivery records the selected Memory use once through the REL writer and retains the selected Observations in the same turn frontier.

Scoped chat binds an optional REL and the trusted host's revocable active PHY to one turn. Gateway validates the credential, mounted owner and active binding before decision disclosure and before returning results. The shared ranking carries owner-qualified exact revisions in one ordered list. Before ranking routed PHY Memories, Gateway checks the exact primary, content, and grounding turns in any mounted source REL the Instance can read. A removed turn excludes its dependent Memory. Before host handoff, checked acceptance, and recovery, Gateway rechecks selected PHY sources along with the current owner evidence. The delivery manifest binds the PHY owner and history generation. Only selected REL Memories can earn a REL Freshness receipt. [Ordinary recall and inspection](../public-product-api.md#host-admitted-chat-retrieval)

These are library integration contracts, not wire protocol/deployment documentation. Exact public signatures are re-exported through [`src/lib.rs`](../../src/lib.rs) and [`crates/reliquary-runtime-gateway/src/lib.rs`](../../crates/reliquary-runtime-gateway/src/lib.rs); the CLI and operator guides own user-facing invocation details.

A Context retrieval projection binds the exact inspected revisions and final package or follow-up to the authenticated receiving turn. Gateway seals the projection and the admitted REL award subset using the existing Memory delivery operation identity. It accepts confirmation through the bound host status interface and records use through the owner-session receipt writer. The Root controller retains the same-turn exact reference gate and deduplicates awards across delivered results. An unknown status holds publication and the host can reconcile retained operations on resume. [Root controller](../../src/retrieval/memory_context.rs) · [Gateway confirmation](../../crates/reliquary-runtime-gateway/src/instance_context_delivery.rs)

Gateway derives a stable explicit Memory request ID from the trusted host turn and recording REL generation. The worker checks the originally admitted PHY route. Outcome reads recheck the source grant and standing and confirm the exact private revision when the result lives in PHY. [Explicit Memory API](../public-product-api.md#explicit-memory-requests)

### Conversation handoff

[Gateway move publication](../../crates/reliquary-runtime-gateway/src/instance_native_import.rs) checks both owner grants and any routed PHY under the active credential. It reserves the two mounted writers in owner order. The host persists its intent before calling, publishes the destination binding against the matching receipt and blocks conflicting chat edits until completion. Persist the work flags on the receipt and resume each indicated owner after activation. The destination continues with its authorized PHY, while the source re-extracts local evidence only. Recheck grants before resuming governed work. Hosts must handle `UnsupportedVersion` by requiring an updated Core. [Move API](../public-product-api.md#conversation-moves)

## Failure, recovery, and invariants

A nonretryable Entity or embedding provider rejection yields a non-success Held processing receipt with a separate blocked diagnostic (not retry). Entity errors carry the actual extraction or resolution stage, General or Decision role, and durably settled mention counts across parallel drain. Accepted source records remain the resume authority; the driver does not automatically retry, reroute, or relax provider policy on 403.


Authorization is checked at the Instance boundary and again for sensitive operations such as owner mutation, queue cancellation, and external memory delivery. Stale prepared retrieval is rejected against current owner state. Unknown host status leaves an operation held for later reconciliation; it is not interpreted as success or failure. Queue and stream journals replay bounded local state after restart; external recipient replay requires a fresh authorized snapshot. A real host's durability, status, idempotency, and cancellation behavior is outside the proof boundary of Gateway unit tests.

Gateway emits operation outcomes on the `reliquary::diagnostics` target. It projects typed failures before a retry or a held result consumes them. Operation references correlate a synchronous host request with its Core error. A managed attempt uses its own reference. Native services can install the shared bounded local sink under their profile lease before mounting owners. The sink accepts only the normalized diagnostic fields and writes asynchronously. [Diagnostics implementation](../../crates/reliquary-runtime-gateway/src/diagnostics.rs) · [Operator workflow](../operator-workflow.md#read-runtime-diagnostics)

Live status belongs to the mounted owner. The Perception worker projects its admitted attempt, actual endpoint waits and scheduler deadline alongside the existing diagnostic. A committed Observation batch or audit receipt advances the latest progress timestamp. Mount removal drops the projection, and route or grant changes make old entries invisible. Status reads use the existing operator authority and leave the scheduler and persistence paths independent. [Live projection](../../crates/reliquary-runtime-gateway/src/live_status.rs) · [Perception worker](../../crates/reliquary-runtime-gateway/src/instance_perception.rs)

For dedicated managed-stage commands, the Perception-only runtime binding leaves background Dream and Identity unchanged. A deferred REL Observation review retains its typed retry diagnostic and deadline until settlement or changed standing removes the retry; an idle outer poll does not hide it. For shared Ego, the runtime distinguishes exact-current publication from quiescence below cadence only when the accepted completion covers the durable audit frontier and the current change count has been fully scanned. The CLI can therefore report a drained schedule without claiming an unrefreshed summary is exact-current.

The shared audit and Ego workers register at their existing admission boundaries. The native import and processing coordinator register source staging and running stages and track each owner's committed work. The native Dream owner worker publishes import-scoped source counts and fixed-capture pair counts to its exact live job row after durable updates, separately for local REL and routed PHY. The job can be observed through the mounted owner without opening a second writer, and a cold named-import query reconstructs the same counts from the durable ledger. Foreground recall status lives with its exact Root controller, outside the owner projection, and uses the existing retrieval binding checks. [Processing coordinator](../../crates/reliquary-runtime-gateway/src/instance_processing.rs) · [Live work API](../public-product-api.md#live-work)

Live and native import coordinators share the Entity stage operations and use the same authorized Memory cohort for extraction, Dream, and resolution. The named import processes the Memories it routed into the paired PHY through Dream, with a resumable first-pass frontier. Gateway captures owner-local text under the scoped read and rechecks the paired source and destination before publishing exact span metadata. For an older sealed import the coordinator verifies the existing settlement, fills missing span metadata, settles any pending routed PHY Dream passes, and resolves entities against the settled graph through ordinary owner publication. [Native import API](../public-product-api.md#native-and-copied-source-import-contracts)

An import can resume after the configured Insomnia model changes. New extraction uses the active route; a reclaimed extraction checkpoint keeps the original model for publication. Gateway still validates the held Episode and owner, the authorized PHY destination, and the accepted embedding profile before using the saved work. A checkpoint created without a routed destination can bind the first authorized PHY; a checkpoint already bound to another PHY cannot be redirected.

The import, live and maintenance coordinators share the fixed-pool Dream runner. Inference runs outside the owner writer. Gateway reacquires the authorized writer to save result pages and publish grouped effects. The REL and an authorized routed PHY resume their own saved captures independently. [Dream runner](../../crates/reliquary-runtime-gateway/src/fixed_dream.rs) · [Owner recovery](owner-session.md#fixed-pool-dream-recovery)

Configured Dream maintenance checks writable REL and active PHY admissions even while their hosts are quiet. Its paged cursor caches the next due time and shares the processing lease with ordinary work. A live drain settles ready first passes before maintenance. The timed worker yields to current processing and resumes a closed owner's due work after writable reopen. Both paths reuse the configured Dream and embedding routes, current authorizations and copied-source rechecks. [Managed worker](../../crates/reliquary-runtime-gateway/src/dream_maintenance_worker.rs) · [Live stages](../../crates/reliquary-runtime-gateway/src/live_processing.rs)

Governed copied-source processing publishes Archive vectors under its publication fence. Local file imports can publish an Archive generation separately using the staged or settled writer for that REL. The read-only current-generation check requires a REL grant and reports only active generations at the current Archive cut. [Archive publication](../../crates/reliquary-runtime-gateway/src/instance_vectors.rs) · [CLI reference](../reference/cli.md)

Owner processing retains the safe diagnostic from a failed endpoint call in the terminal stage status. Provider backpressure carries its retry interval when supplied. A subsequent call or a stage change clears the previous endpoint result so a later validation stop gets its own diagnostic.

Live and native owner processing retry a failed transient inference request twice with a short delay. HTTP 429 defers the current attempt immediately with its provider retry interval when supplied. After a retryable dependency failure, the job reports `deferred` with a content-free diagnostic. Insomnia stores the next eligible time with the current attempt so an automatic or reopened worker can claim it, and `Gateway::start_insomnia_workers` acquires owner worker leases with rollback on spawn failure. Primary REL/PHY writer scopes, Insomnia claim/checkpoint/commit paths, and host dispatch/reconcile/cancel hold `credential_publication.read()` across the revocation fence; `Gateway` identities use monotonic `AtomicU64` IDs; `CapabilityRouter::refresh()` preserves concurrent ownership debt; `stable_host_operation_id` hashes length-prefixed inputs with SHA-256; `ConversationQueue` validates frames in place without cloning the projection and handles 0-byte crash recovery; and background worker loops hold their mutex around Condvar wakeups and restart exited handles. Revoked access, invalid accepted evidence, and uncertain durable publication without a safe retry remain blockers.

Native import vector preparation and seal verification inspect the authenticated current owner record for each routed PHY Memory. Exclude records that are already archived from the vector coverage requirement; a missing routed ID remains an error, and Dream coverage still applies to every copied routed ID.

A fresh hold during PHY Ego stage publication is deferred under the existing worker backoff. Polling retries only the recorded null synthesis or verification receipt; it never clears a valid receipt or bypasses the final publication check.

A concurrent Insomnia drain retains the provider diagnostic that actually stopped admission, even if another in-flight claim succeeds. A hard block wins over a retryable pause; among pauses, the latest absolute retry deadline ranks first. Unmodified provider retry hints remain in the diagnostic. The queue's earliest retry remains distinct from the selected provider pause; the terminal report exposes its remaining time as provider_retry_ms and the live countdown uses that same deadline.

Insomnia extraction errors and all-rejected candidate batches emit allowlisted, content-free validation reason codes, never raw provider replies or source text. The existing retry and hold dispositions remain distinct.

Entity Extraction and Resolution run independent bounded waves with one durable owner writer. Extraction retains successfully validated siblings; Resolution publishes only the settled prefix before a gap, and rechecks candidate evidence before committing. Concurrent failures prioritize authorization and provider blocks, then nonretryable provider rejections and provider pauses above local capacity waits. A provider 429 or rejection without a hint cannot be masked by a local permit timeout.

Explicit import Ego mode resumes a saved PHY refresh or starts a fresh subthreshold one. Sharing with Perception retains actual tracked bootstrap/refresh checkpoints; compatible but idle shared eligibility does not force the independent explicit import worker to wait for five changes.

The configured runtime sends sanitized General and Decision payloads and tool results using system and provider policy. Request-local aliases are restored before product validation; ambiguous sensitive spans fail closed. The live diagnostic retains typed provider rejection without raw response content or credentials. Provider refusals never implicitly change route or privacy settings.

## Code map and tests

- Mounts and grants: [`crates/reliquary-runtime-gateway/src/gateway_mounts.rs`](../../crates/reliquary-runtime-gateway/src/gateway_mounts.rs), `instance_owner.rs`, and `instance_management.rs`.
- Durable queue: [`crates/reliquary-runtime-gateway/src/conversation_queue.rs`](../../crates/reliquary-runtime-gateway/src/conversation_queue.rs); host calls/reconciliation: [`host_runtime.rs`](../../crates/reliquary-runtime-gateway/src/host_runtime.rs); lifecycle/capabilities: `host_lifecycle.rs`; stream replay: [`generation_stream.rs`](../../crates/reliquary-runtime-gateway/src/generation_stream.rs).
- Tests exercise stable host ids, uncertain handoff/reconcile, cross-Gateway router rejection, queue reopen, stale retrieval rejection, principal/grant checks, and bounded generation replay in these modules and `crates/reliquary-runtime-gateway/src/tests.rs`.
- External host-facing public surface: [`crates/reliquary-runtime-gateway/src/lib.rs`](../../crates/reliquary-runtime-gateway/src/lib.rs) and the retained consumer integration test at [`tests/external-consumer`](../../tests/external-consumer).

## Extension seams

Add owner/domain semantics to Application or the relevant semantic package, not to Gateway. Add external capability behavior behind `TrustedHostAdapter` and make stable idempotency/reconciliation requirements explicit. Keep all mutable store operations in Gateway workers and owner-session; expand public host contracts only when a concrete host integration requires the capability.

## Configured worker admission

[Processing](../../crates/reliquary-runtime-gateway/src/instance_processing.rs) assigns unique leases to concurrent Insomnia claims. [Fixed Dream](../../crates/reliquary-runtime-gateway/src/fixed_dream.rs) passes endpoint quotas and bindings through the observed endpoint. Background loops check owner eligibility before admission. Perception retains the installed route pointer for lifecycle fencing while executing on the owner-specific endpoint. See [execution controls](../configured-runtime.md#execution-controls).



## Related docs

- [Reliquary source and binary distribution terms](../../README.md#license)
- [Application workflows](application.md)
- [Owner sessions](owner-session.md)
- [Switchboard](switchboard.md)

## Notes

The adapter trait defines obligations for an integration. It cannot establish that an external host implementation satisfies them.
