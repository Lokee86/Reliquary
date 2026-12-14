# Runtime configuration and inference contracts

Parent index: [Planning](./INDEX.md)

## Purpose

Let an operator choose which parts of Reliquary run, how much work they may do, what each inference request asks for and how its answer is checked. The same choices must govern a standalone import, an embedded runtime and a managed host. Operators must be able to explain a result, change policy safely and resume work without losing accepted history.

## Overview

**Proposed for Core, CLI, Hermes and Mercury.** The [implementation plan](runtime-configuration-plan-2026-12-13.md) sets the delivery order. Examples and commands below describe the target interface. [Configured runtime](../configured-runtime.md) documents the shipped interface. An upgrade with no configuration edits preserves current behavior.

An operator should be able to do all of the following without rebuilding Core.

- Capture conversations for one REL, run Insomnia only on request, and keep automatic processing on another REL.
- Give foreground recall priority over background work. Cap concurrent provider calls across every owner and limit Dream to two workers.
- Change the Dream verifier while keeping the classifier, preview which results could be reused and explicitly recheck selected pairs.
- Run Perception without producing Ego summaries, or keep an approved Identity in context while both background systems are off.
- Export a preset, inspect its changes offline and bind it to another host's own providers and credentials.

### Starting point

| Existing behavior at `4d443cb5` | Required change |
|---|---|
| [CVCFG and model routes](../configured-runtime.md#route-selection) store protected credentials and select shared endpoints. Hosted transports can supply their own bindings. | Resolve one typed policy for every entry point, including hosts without a CVCFG file. Preserve route fallback and credential ownership. |
| [Root configuration](../../src/configuration.rs) saves fragment, retrieval and Dream settings. The configured runtime passes routes and retrieval settings through. | Report stored and effective values separately. Prove every supported field changes the intended behavior. |
| [Archive publication](../../crates/reliquary-owner-session/src/session/archive_vector_publication.rs) uses eight turns with two overlapping. [Passages](../../crates/reliquary-archive/src/archive/fragment_passages.rs) split at 12,000 UTF-8 bytes. | Apply one resolved policy to definition, enumeration, embedding and reopen. Keep existing definitions readable. |
| The stored Dream concurrency default is 12. [Fixed-pool Dream](../../crates/reliquary-application/src/dream_fixed_pool/evaluation.rs) caps evaluation at eight. | Preserve the old effective ceiling on upgrade. Show the discrepancy and let an explicit edit choose a supported value. |
| Prompts, output shapes, evidence checks and version identifiers live in individual semantic packages. | Expose every inference operation, including nested calls, retries, decisions, embeddings and verification. Keep the semantic package responsible for validation. |

For a legacy profile, show previously unused values as **stored only**. Preserve its effective behavior until the operator explicitly adopts those values or replaces them. An unrelated route edit must never trigger a different Archive split or a higher worker count. New profiles start with the effective defaults. Every newly editable setting must have an active consumer.

## Configuration ownership and precedence

Root owns the public typed settings, validation, preview, effective policy and revision history. Switchboard owns the CVCFG encoding, protected routes, credentials, provider capabilities and transport. Gateway enforces grants, dispatch, leases and publication checks. Application selects work and records its inputs. The semantic packages define operation contracts and their accepted domain results. Owner sessions remain the only durable publication boundary.

Resolve ordinary values in this order, with the last explicit value winning.

**Product defaults → profile defaults → profile operation → owner defaults → owner operation**

A profile belongs to a standalone user or authenticated host. Owner overrides follow a stable REL or PHY ID across path or mount-order changes. An owner default can therefore replace a profile choice for that owner. Authority limits and parent mode gates apply after resolution.

- Omission inherits. An explicit reset removes the override. Scalars replace, keyed records merge by field and ordered lists replace as a unit. A contract revision is indivisible. Reject duplicate keys, ambiguous selectors, invalid ranges and unsupported fields. Distinguish an empty list from inheritance.
- Governance and host restrictions always apply. Intersect permissions, destinations, data classes and model capabilities. Take the smallest applicable hard resource limit. An operation cannot reopen a disabled parent. Reject attempts to bypass restrictions and explain the constraint to an authorized operator.
- Local configuration authority belongs to the local operator. A governing service owns protected settings and shared limits. Give delegated administrators explicit scope for config read, edit, apply, contract administration and reprocessing. An owner grant alone confers none of those administrative powers. Recheck access to each participating owner separately.
- A shared REL must have one authoritative policy for durable background work. Personal preferences may narrow a caller's recall or presentation. They cannot make workers race to publish different policies. REL-to-PHY and cross-REL operations require both owners' applicable restrictions and existing consent. Resolve the writer's policy and block conflicting requirements before reading or disclosing evidence.

Continue to read CVCFG 1.0, preserve unknown nonreserved objects and use defaults for absent settings. Store changes in versioned, validated objects. Protect policy and contract references from tampering along with route bindings. Use a required format version that incompatible readers and writers reject before dispatch or save. If this needs a format upgrade, make it explicit and reversible before activation. Keep credentials in their existing store. Never put them in RELs, PHYs, presets, logs or receipts.

### Portable presets

Provide a versioned JSON interchange format with a published schema and offline validation. The example is a profile override. The route and contract names are local references that must resolve before activation.

```json
{
  "format_version": 1,
  "limits": { "inference_in_flight": 6, "background_in_flight": 4 },
  "systems": {
    "insomnia": { "mode": "automatic", "workers": 2 },
    "dream": { "mode": "automatic", "workers": 2 },
    "perception": { "mode": "manual" },
    "ego": { "mode": "off" }
  },
  "operations": {
    "dream.verify": {
      "contract": "checked-links@2",
      "route": "verifier",
      "max_output_tokens": 768,
      "timeout_ms": 30000
    }
  },
  "archive": { "turns": 8, "overlap": 2, "passage_bytes": 12000 },
  "retrieval": { "candidate_limit": 30, "result_limit": 10 }
}
```

Export only selected policy and shareable contract definitions. Replace account, credential, owner and endpoint bindings with unbound aliases. Exclude original evidence, saved results and private examples. Preview custom text for review before sharing. Import into a draft, show missing bindings and incompatible versions, and require explicit local approval to apply. A preset cannot grant access, execute code, resolve arbitrary files or contact providers.

## System controls

Each producer has three modes. **Automatic** admits eligible scheduled, live, import and explicit work. **Manual** admits only a specifically authorized run with a bounded target. **Off** refuses new automatic and manual production. A manual run cannot enable dependencies implicitly. A temporary pause remains independent of mode. Resuming a pause cannot enable an off system.

| Control | Independent responsibilities and dependencies |
|---|---|
| Capture and Archive | Gate capture, Echo inclusion, Episode construction, lexical indexing, fragment generation and vector publication separately. Permit authorized raw capture and source reads with all inference off. |
| Insomnia | Gate extraction from accepted Episodes, supporting evidence, ownership classification and explicit retention requests. A disabled extractor leaves work pending and tells a requester why. Never redirect private output to a REL when the admitted PHY is unavailable. |
| Dream | Separate initial organization, recurring maintenance, classification, required verification and Community processing. Preserve settled pairs and cooldowns. A required verifier that cannot run blocks the affected publication. |
| Entities and Identity | Control mention extraction, local resolution, cross-REL discovery, comparison and reconsideration independently. Preserve an operator's confirmed separation. Cross-REL work always needs the relevant grants on both owners. |
| Relationships | Control typed Relationship proposal, review and publication independently of Dream graph links and relational Observations. Current [live](../../crates/reliquary-runtime-gateway/src/live_processing.rs) and [import](../../crates/reliquary-runtime-gateway/src/processing_stages.rs) paths have no automatic proposal source. Preserve that default. Automatic mode requires a registered, source-authorized proposal contract with exact participants, roles, quotes, evidence and verification. |
| Perception | Control discovery, synthesis, receptors, contribution, verification, review and claim embeddings by owner. Source withdrawal still invalidates affected results while inference is off. |
| Ego and assistant Identity | Separate REL topic summaries, PHY summary, compression, verification, Pins, Anchors and context inclusion. Identity here means the user's authored assistant persona. Independently control drafting and inclusion. Saving a draft and activating an Identity retain their explicit user decisions. |
| Shared Memory Web audit | Compute enabled consumers and permitted evidence before discovery. Run for either Ego or Perception alone. Combine calls only for compatible contracts, routes, scopes and budgets. Record coverage and delivery per consumer. An inactive list receives no prompt, output, work receipt or coverage credit. |
| Freshness and Chronos | Configure scoring, propagation, due work and temporal interpretation. Preserve required historical accounting, timestamps and the existing proof of confirmed use. Optional inference can wait while deterministic lifecycle checks run. |
| Retrieval and context | Control lexical, vector, hybrid, agentic and graph retrieval, availability hints, temporal decisions, context investigation, compaction and delivery. Keep production switches independent from permission to read valid stored results. |

### Dependencies and transitions

Validate the graph for each owner and requested target. Name the first blocked operation, missing input and available remedy. Distinguish unsupported, disabled, manual, paused, waiting for input, missing route, budget exhausted, deferred, held, failed and complete. A disabled task earns no completion receipt. Reject a requested automatic configuration with an impossible required dependency. An otherwise valid manual or dormant stage can wait for compatible existing inputs.

Preserve the [import stage order and target semantics](../../crates/reliquary-application/src/processing_plan.rs) and the independent routed PHY frontier. For example, an operator can capture with Dream off. A request for a full import that still requires Dream must report the incomplete stage and retain its checkpoint. Offer a separate capture-only target. Never manufacture a Ready receipt, skip historical Freshness or make an unrelated owner wait for a disabled optional stage.

On disable, stop new admissions and retries, cancel cancellable calls, and check the revision again before committing any outstanding answer. A publication that already committed remains valid. Release leases and retain pending work with its exact source and destination. Re-enabling resumes from compatible checkpoints and shows the backlog before dispatch. Suppression of new work never deletes prior Memories, changes a saved Identity, cancels an explicit separation, bypasses revocation or delays required deletion and invalidation.

## Custom inference contracts

Register each individual operation that can cause inference. A route selects **where** a request goes. A contract specifies **what** the request contains and **which results** Core may accept. Operators can override either independently. Publish a machine-readable catalog with stable operation IDs, default contract revisions, field types, limits, availability, required capabilities and editable examples. Treat an unregistered inference call as a coverage failure.

| Family | Operations that need separate entries |
|---|---|
| [Insomnia](../../crates/reliquary-insomnia/src/model_pipeline.rs) | Evidence ledger, evidence follow-up, synthesis and wording, ownership and metadata, corrective requests. |
| [Dream](../../crates/reliquary-application/src/dream_fixed_pool.rs) | Pair classification, independent verification, temporal interpretation and Community naming when invoked. Distinguish initial and maintenance policy. |
| [Entity and Identity](../public-product-api.md#cross-rel-entity-identity) | Mention extraction, candidate decision, admission, resolution, cross-REL comparison and review. Include each model call in staged evaluation. |
| Relationships and [Perception](../architecture/semantic-processing.md#observation-inference) | Relationship proposals and checks, ordinary and relational Observation synthesis, each receptor type, contribution, challenge, verification and reconsideration. |
| [Shared audit](../../crates/reliquary-memory-audit/src/discovery.rs) and [Ego](../architecture/semantic-processing.md#ego-summary-verification) | Discovery for each enabled list, follow-up lookup requests, topic grouping where model-backed, REL drafting and checking, PHY synthesis, refresh, compression, verification and host-assisted Identity drafting. |
| [Recall and context](../public-product-api.md#memory-context-retrieval) | Query refinement, candidate approval, graph traversal decisions, Chronos decisions, availability hints, Context Agent investigation, tool continuations, final packaging and any model-backed compaction or summarization. |
| [Vectors](../public-product-api.md#vector-and-hybrid-archive-search) | Archive passages, Memory bodies, claims, receptors, queries and compatibility probes. Expose document and query input semantics, batching, dimensions and normalization. |
| Provider and host calls | Native structured decisions, completion adapters, fallback calls, explicit synthetic probes and host-backed equivalents. A purely deterministic stage exposes policy and emits no inference request. |

This table is a minimum inventory. Trace every endpoint invocation through the CLI, hosted adapters, governance service, jobs and replay paths. Require a catalog entry, validator, owning package and scripted test for each path. A new provider adapter or model-backed feature must satisfy the same rule.

### What can change

| Contract part | Operator controls | Enforced boundary |
|---|---|---|
| Inputs | Instructions, role messages, template, examples, evidence selection and order, optional context, truncation and token budget. | Typed placeholders can reference only scoped, redacted inputs. Preserve required source IDs, ordering, time references and citation boundaries. |
| Interaction | Model, provider, endpoint alias, reasoning effort, temperature, sampling and output limits, structured response mode, tools, decision questions and choices. | Validate capabilities before dispatch. Restrict tool access, argument schemas, call count, duration, response bytes and recursion. No prompt can acquire a grant. |
| Outputs | Versioned response schema, field names, enum labels, mappings to typed results, abstention, confidence requirements and rejection rules. | A bounded declarative adapter maps every accepted variation to the operation's typed result. Reject ambiguous mappings, invalid spans, unknown candidates, invented citations and unsupported choices. |
| Quality | Verification rubric, examples, thresholds, independent verification route, repair prompt and maximum attempts. | Preserve mandatory checks and separation of stages. A failed or missing verifier cannot approve a draft. Required evidence and publication invariants remain in Core. |
| Embeddings | Document and query formatting, prefixes, input modes, dimensionality, normalization and transport batch size. | Preserve compatibility checks, finite values, ordering, coverage and profile isolation. Do not silently mix incompatible rows or relax acceptance probes. |

Contracts are versioned data. Support inspecting and forking built-ins, validating a draft, comparing rendered synthetic requests and expected replies, activating a revision and reverting to a previous revision. Templates and schema mappings use a bounded, deterministic language with no arbitrary code, dynamic imports, network access or access to credentials. Reject unknown placeholders, excessive expansion, recursive references and output shapes without a valid domain mapping.

### Example verifier revision

The [current Dream verifier](../../crates/reliquary-dream/src/verifier.rs) checks a proposal against two Memories. Its [schema](../../crates/reliquary-dream/src/verifier_schema.rs) requires three independent answers. Here is a proposed contract override for the preset above. It inherits the typed inputs and renames the evidence field in the provider response.

```json
{
  "operation": "dream.verify",
  "id": "checked-links",
  "revision": 2,
  "extends": "builtin/dream.verify@v1",
  "instructions_append": "Treat a shared timestamp alone as insufficient evidence. Use uncertain when the excerpts do not settle a question.",
  "response_fields": {
    "relation_supported": "relation_supported",
    "direction_supported": "direction_supported",
    "evidence_supported": "quotes_support_proposal"
  }
}
```

Each key names a required Core field and each value names the provider field to read. Generate the provider schema from this mapping. Test all three `yes` answers, one `uncertain` with two `yes` answers, a `no`, a missing field and an unknown value. Core still derives the verdict. Reject a draft that maps two independent checks to one answer. Pin the resolved base and override digests at activation. A new domain meaning requires an explicit versioned Core change.

## Processing and resource policy

Every setting has a type, unit, supported bounds, default, allowed scopes, required capability, activation timing and effect on saved work. The catalog shows the actual maximum for each deployment. Invalid values fail validation. Where a host or parent imposes a tighter valid ceiling, show both the requested and effective values. Never silently ignore a saved option.

| Area | Settings and behavior |
|---|---|
| Concurrency | Independent worker counts, in-flight requests, per-provider and per-model limits, per-owner shares, batch item and byte limits, queue capacity and backpressure. Separate foreground and background allowances. A worker may prepare work without owning an inference permit. |
| Scheduling | Live, import, explicit and maintenance triggers. Priorities, fair queueing, idle conditions, minimum intervals, audit sample sizes, change thresholds, cooldowns, catch-up bounds and quiet hours with time zone. A missed interval cannot trigger unlimited catch-up. |
| Archive and extraction | Capture exclusions, Episode boundaries, turn and evidence budgets, fragment length and overlap, passage bytes, extraction thresholds and candidate caps. Require positive lengths and overlap smaller than the window. Preserve branch boundaries and valid UTF-8. |
| Search and context | Lexical and semantic weights, candidate and result limits, reranking, graph depth and breadth, evidence bytes, context allocations, follow-up limits, compaction trigger and raw tail. Preserve source and owner filters. Use the [current retrieval bounds](../configured-runtime.md#product-settings-and-cvcfg-contract) as the compatibility baseline. |
| Knowledge maintenance | Dream pool and nomination limits, duplicate and supersession policy, Entity matching thresholds, Community recomputation, Freshness decay, reinforcement, propagation depth, reversal, archival thresholds and eligibility. Account for policy versions in historical scoring. |
| Cost | Input and output token budgets, requests per interval, per-job caps, daily and monthly spending ceilings, price units, price schedule version and reset time zone. Expose reservations, actual usage, estimates and unknown usage separately. |
| Resilience | Connection, request and whole-job deadlines, retries by failure class, exponential backoff with jitter, provider retry intervals, cooldowns, circuit breaking and ordered compatible fallback routes. Reject fallback cycles. Bound retries across nested calls. |
| Privacy | Source and role exclusions, redaction rules, data classes allowed per operation and destination, local-only execution and offline mode. Local-only allows approved local inference. Offline verification makes no provider call. Apply restrictions before request assembly and to every fallback, repair and tool step. |
| Storage | Checkpoint cadence, journal and diagnostic retention, backup schedules and destinations, copy verification, space thresholds, reclamation and explicit retention policy. Surface predicted impact and required privileges. Retention expiry proposes maintenance. Destructive work needs separate authorized execution and existing create-only protections. |
| Diagnostics | Logging level, safe inference traces, sampling, retention, queue and request latency, retry reasons, cache reuse, utilization, token and cost reporting. Default to metadata. Exclude secret values, raw prompts, answers and owner evidence from ordinary diagnostics. |

### Dispatch and accounting

Use one coordinator per runtime authority. A governing service accounts for all hosted clients in its scope. Independent standalone processes have separate budgets unless they share that authority. State the scope on each limit. Preserve one scheduling authority per owner and specialty. Parallelize eligible preparation and inference, then revalidate and serialize writes through the owner. Never hold an owner writer while awaiting a permit, timer or provider.

Admit a provider attempt only when **all** applicable limits permit it. Reserve capacity and the bounded worst-case cost before dispatch. Apply admission to retries, tools that call a model, verification, fallback and online probes. Release permits on every exit. Reconcile usage exactly once per attempt, retain conservative reservations across crashes and never count a missing receipt as zero cost. If price or usage bounds are unknown under a hard spending cap, hold the attempt and explain why. Reducing a limit prevents excess new admissions while existing permitted calls finish.

Preserve default route selection on upgrade. Additional fallback after a provider error requires explicit policy and a compatible contract, embedding profile, privacy scope and cost reservation. Retry only eligible failures. Honor provider backpressure. Never retry a permission denial as a provider problem or bypass a scope by changing routes. Waits must be interruptible, visible and bounded.

## Change control and recovery

### Preview and apply

1. Read a revision, edit a draft and validate it offline. Show the effective value, source layer, enforced ceiling, dependency path and activation boundary for every changed field. Estimate affected owners, queued calls, contracts, vectors, storage, time and cost. Label estimates and unknowns. Preview cannot dispatch, migrate credentials, mutate owner files or advance work.
2. Bind approval to the exact draft digest, actor, authority, target owners and expected revision. Revalidate grants and dependencies at apply. Reject a stale edit with a fresh diff. Publish an immutable revision atomically within its authority, with a request ID for idempotent retries. A crash leaves either the previous or the complete new revision readable. Report each authority separately when several must be changed.
3. Apply limits to new admissions. Bind semantic choices to a work attempt. Before sending data and again before publishing, recheck current authorizations, source versions, restrictions, mode and relevant contract identity. A tighter restriction takes effect immediately for future actions. Discard incompatible in-flight answers and record why. Mark changes needing a reopen, regeneration or host restart as pending until acknowledged.
4. Roll back by promoting an earlier validated policy as a fresh revision. Recheck present grants, destinations, model availability and compatibility. Keep prior receipts and published results. Policy rollback cannot undo a disclosure, charge, deletion or accepted owner mutation.

### Provenance and selective reprocessing

Record an immutable, versioned digest of the resolved contract contents, templates, examples, schema mapping, verifier, enabled tools and semantic settings. Include the effective provider and model identity, compatible endpoint scope, input semantics, relevant policy versions and ordered source revisions in the result binding. Use deterministic encoding. Record which route actually answered. Keep receipt data free of credentials, raw user content and private endpoint URLs.

Keep the full config revision for audit separate from the operation's semantic digest. A new worker count must not invalidate embeddings. A changed upstream result must invalidate dependent pending work even when its prompt is unchanged. A label reused for changed content must yield a different digest. Link each accepted inference result to its binding through an owner-compatible receipt or existing protected journal. Report older outcomes without a known binding as legacy. Never invent a provenance record for them.

| Change | Effect on saved work |
|---|---|
| Worker cap, quiet hours, retry interval, log level | Change future scheduling and observation. Reuse valid saved results. |
| Search weight or context budget | Apply to the next request. Preserve the current authorized query and delivery evidence. |
| Dream verifier prompt | Invalidate incompatible pending verification. Reuse a compatible saved classification against unchanged evidence. Make accepted pairs available for explicit review. |
| Archive window, passage limit or embedding semantics | Build a replacement generation against the authorized source cut. Validate coverage and compatibility before switching. Keep the old generation readable under its matching profile while allowed. |
| Freshness or maintenance formula | Record the effective boundary. Replay historical events with their original policy. Require an explicit migration for a retrospective recomputation. |
| Revocation, deletion or stricter disclosure rules | Immediately prevent newly forbidden work and reuse. Run mandatory source invalidation even if every optional system is disabled. |

Offer a read-only reprocessing plan by owner, operation, contract revision and source range. Show reusable work, affected dependents, blockers, costs and the order of execution. Require explicit approval for an exact plan. Checkpoint progress, resume idempotently and stop on stale source or policy. Preserve superseded results as history under existing retention rules. Replaying a result must never double-credit Freshness or duplicate a Memory, graph effect, bill or delivery.

Native import resume continues to verify the accepted embedding compatibility profile and use current inference routes. Revalidate any saved inference output before reuse. Other workflows retain their recorded bindings and hold for explicit recovery if those bindings are no longer allowed. Keep the admitted principal, source receipt, owner IDs and destination PHY stable. Reopening, moving a conversation, restoring a backup or switching profiles cannot grant a new destination access.

## Operator experience

Expose the same typed validation, effective values, revision and status through Root, the CLI, the governing service and trusted host settings. Hermes and Mercury can present simple modes first, with advanced per-operation controls. Preserve host-owned endpoints. Model-facing tools cannot edit policy, authorize a reprocessing plan or approve their own contract.

| Proposed CLI surface | Expected result |
|---|---|
| `config describe`, `config show --effective --owner ID`, `config explain OPERATION --owner ID` | Catalog, defaults, limits, provenance, active revision, consumers, chosen route, enablement and the precise reason for running, waiting or being held. |
| `config export`, `config import --draft`, `config diff`, `config preview` | Redacted preset, validation errors with field paths, draft changes and impact estimates. No live mutation. |
| `config contract list`, `show`, `fork`, `validate`, `test` | Operation inventory, immutable built-ins, editable drafts and offline synthetic cases for request rendering and response validation. |
| `config apply`, `config history`, `config rollback` | Revision-checked activation, actor and digest history, adoption by each runtime and pending changes. |
| `processing status`, `processing run`, `processing reprocess --preview` | Current mode, reason, active jobs, queue depth, available capacity, next eligible time, spend, checkpoints and scoped manual work. |

Preserve existing command behavior and JSON fields. Keep `config verify` offline. Only explicitly selected online probes may exercise a provider during configuration. They use bounded synthetic requests, current privacy controls and normal accounting. Reuse [hosted processing controls](../public-product-api.md#hosted-source-processing-controls) for pause, resume and exact retry.

## Related docs

- [Delivery order, tests and release gates](runtime-configuration-plan-2026-12-13.md)
- [Current configuration and defaults](../configured-runtime.md)
- [Switchboard](../architecture/switchboard.md) · [Gateway](../architecture/gateway.md) · [Profile governance](../architecture/governance.md)
- [Semantic processing](../architecture/semantic-processing.md) · [Owner sessions](../architecture/owner-session.md)
- [Live recovery and controls](live-recovery-and-controls-spec-2026-12-01.md) · [Ego Identity](roadmap.md#ego-identity)

## Notes

This specification covers operator choices and the mechanisms required to enforce them. Existing authorization, source integrity, credential protection, typed result validation, verified publication, consent and recovery guarantees remain mandatory. Configuration cannot introduce a new storage engine, executable plugin or unreviewed owner format. Any required durable format change needs a compatibility decision and migration tests before release.
