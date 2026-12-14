# Runtime configuration implementation plan

Parent index: [Planning](./INDEX.md)

## Purpose

Deliver configurable processing and inference in reviewable increments. An operator must be able to trace each setting from its source through the actual call or scheduling decision to an observable result. Read-back of a saved setting alone cannot close a work item.

## Overview

**Implementation in progress.** Implement the [configuration specification](runtime-configuration-spec-2026-12-13.md) against the baseline at Core `4d443cb5`. The first working demonstration changes a Dream verifier and a worker limit on one REL, leaves another REL unchanged and survives an interrupted run. Use that path to prove the configuration, validation, accounting and recovery design before broad rollout.

| Milestone | Work | Exit condition |
|---|---|---|
| Baseline and resolver | 1–3 in order | Existing profiles behave as before. Offline preview explains their effective policy. |
| One complete workflow | 4 and 5 after 3, then 6 | The Dream demonstration passes through Root, Gateway, CLI and reopen. |
| System coverage | 7–10 after 6 | All producers honor modes, every model call is registered and every control has a behavioral test. |
| Operator rollout | 11 and 12 | Standalone, hosted and governed flows agree. Upgrade, rollback and selective reprocessing pass. |

Keep new controls unavailable until their behavior is enforced. Land each numbered item with tests and documentation. Split the operation families within items 7–10 into separate changes. Use the [maintainer map](../architecture/maintainer-map.md) and existing package boundaries.

## Implementation status

The [configuration reference](../configured-runtime.md#runtime-policies) lists the controls available today. The resolver, local policy history, CLI, endpoint admission, owner overrides, Dream bindings and Archive passage settings form the first working subset. Individual steps below remain open until their full acceptance scenarios pass.

| Steps | Remaining acceptance work |
| --- | --- |
| 1–3 | Complete inference-site inventory including indirect tools and probes, complete host capability negotiation and integrate governed revision management. |
| 4–6 | Persist usage and spend reservations, implement scheduling and retries across processes, fence in-flight work on policy replacement, add single-pair manual execution and selective recheck. |
| 7–10 | Complete capture and retention controls, authorized Relationship proposals, shared audit fan-out, assistant Identity settings, Freshness, maintenance and context policies. |
| 11–12 | Finish host and governance parity, migration and protected-profile test matrix, operator diagnostics and release verification. |

## Baseline and resolver

### 1. Inventory calls, settings and saved work

Trace live capture, native import, manual commands, maintenance, recovery, hosted tools, queries, probes and management operations to every endpoint call. Start with [Switchboard](../architecture/switchboard.md), the [processing plan](../../crates/reliquary-application/src/processing_plan.rs) and [semantic owners](../architecture/semantic-processing.md). Record operation ID, contract source, input and output types, validator, route and fallback, consumer, scope, evidence, checkpoint, trigger and retry policy. Include indirect calls from tools and corrective prompts.

Capture current effective values and output fixtures with deterministic providers. Cover an empty profile, standard defaults, an existing customized CVCFG, host-owned routes and protected owners. Record stored Dream concurrency separately from its effective ceiling, and capture actual Archive windows. Add a test that fails when an inference entry point has no operation ID or a setting lacks a consumer or explicit legacy designation.

### 2. Build the typed resolver and offline explanation

Extend [Root settings](../../src/configuration.rs) and [runtime binding](../../src/configured_runtime.rs) with an immutable effective policy, field origins and the operation catalog. Resolve defaults, profile, stable owner and operation overrides with authority limits. Validate dependencies, unsupported settings, route cycles and capability mismatches. Reuse the resolver for hosted endpoints without a config file.

Prove a specific owner override wins, clearing it restores inheritance and a restrictive host ceiling holds. Swap two mount paths, try a missing PHY grant, and compare hosted and standalone results. Assert zero calls, file changes or credential migration during preview. Extend the [external consumer](../../tests/external-consumer/tests/configured_runtime.rs) so public types stay sufficient.

### 3. Persist drafts and revisions safely

Use [Switchboard configuration](../../crates/reliquary-switchboard/src/config_document.rs), [protected bindings](../../crates/reliquary-switchboard/src/protected_config.rs) and the [governance service](../../src/governance_service.rs). Define versioned objects, canonical digests, authentication coverage, revision checks and the compatibility rule for older readers. Implement validated JSON import and export, diff, atomic apply, history and rollback. Provide Root calls and the minimum [CLI](../../cli/src/config_command.rs) needed to exercise them.

Round-trip old files and unknown unrelated objects. Try a stale revision, duplicate request, forged or removed policy, malformed preset, missing alias, interrupted replace, downgrade and restored backup. Use synthetic secret markers to check exports, errors, logs and audit records. Demonstrate a safe reader upgrade or block activation before writing a policy an older runtime could silently ignore.

## One complete workflow

### 4. Enforce admission and resource limits

Build on [owner workers](../../crates/reliquary-runtime-gateway/src/owner_workers.rs), [processing controls](../../src/processing_control.rs) and [live status](../../crates/reliquary-runtime-gateway/src/live_status.rs). Distinguish mode, pause, readiness and a single operator-authorized run. Enforce worker and request limits, priority, fairness, batching, backpressure, quiet hours and bounded retries. Add durable token, request and spend reservations at provider dispatch, with a common path for hosted transports.

Use blocked scripted endpoints, barriers and a fake clock. With two owners, six global permits, four background permits and a provider limit of three, check all three peaks and foreground progress. Reduce limits under load. Cancel, return 429, time out, retry and restart with unknown usage. Verify no leaked permits, double charges, unbounded bursts or waits under an owner writer.

### 5. Bind editable contracts and result provenance

Implement immutable built-ins, draft and fork, rendering, typed schema mapping, validation and synthetic tests. Keep operation definitions in semantic packages. Bind contract and result identity through Application. Compare the [Dream contract digest](../../crates/reliquary-application/src/dream_fixed_pool.rs) with existing saved-work bindings before selecting a compatible receipt representation. Document the reader, migration and rollback path before any new durable encoding.

Use independent classifier and verifier routes. Fork only the verifier. Check that approved field mappings work, unknown choices and forged citations fail, and an input template cannot expose a secret, disallowed source or undeclared tool. Verify route changes, policy-only changes and semantically identical drafts produce the expected reuse decisions. Keep built-in outputs compatible with step 1.

### 6. Prove Dream end to end

Wire the resolver into [fixed-pool evaluation](../../crates/reliquary-application/src/dream_fixed_pool/evaluation.rs), [Gateway dispatch](../../crates/reliquary-runtime-gateway/src/fixed_dream.rs) and [maintenance](../../crates/reliquary-runtime-gateway/src/dream_maintenance_worker.rs). Expose worker limits, pool and candidate quotas, cadence, independent contracts and operator explanations. Apply the same rules to live, staged import and maintenance work.

1. Open two RELs and a routed PHY. Apply a two-worker limit to one REL. Observe two simultaneous eligible calls there and unchanged policy elsewhere.
2. Pause after a classifier result is saved. Apply the [example verifier revision](runtime-configuration-spec-2026-12-13.md#example-verifier-revision) and reopen. Expect no second classifier call for compatible evidence, a call to the new verifier and one durable graph effect for an accepted pair. Hold incompatible saved attempts for explicit replanning.
3. Turn Dream off during a blocked verifier call. Release the answer. Check for zero stale publications, an honest incomplete import target and preserved history. Resume in manual mode for one authorized pair and show no unrelated work.
4. Preview a selective recheck and roll back the policy. Verify independent PHY progress, valid historical proofs and no duplicate Freshness effects.

## System coverage

### 7. Capture, Insomnia and Archive

Apply capture and disclosure policy before staging, then thread Episode settings through [source splitting](../../crates/reliquary-application/src/native_import_workflow/source_episodes.rs). Bind each [Insomnia operation](../../crates/reliquary-insomnia/src/model_pipeline.rs), supporting lookup and metadata call. Apply the configured worker count to the [Insomnia worker](../../crates/reliquary-runtime-gateway/src/insomnia_worker.rs). Add the capture-only target and explicit behavior for blocked retention requests.

Use one fragment policy for definition and enumeration in [Archive publication](../../crates/reliquary-owner-session/src/session/archive_vector_publication.rs). Bind redaction, passage limits and document/query profiles. Test eight turns with two overlapping against four turns with one overlapping. Assert exact ranges, short tails, branching, a multibyte split, vector counts and retrieval citations after reopen. Interrupt replacement and verify the old generation remains usable. Resume an import with changed routes and then with incompatible embeddings. Confirm the original source split and destination stay bound.

### 8. Entities, Identity and Relationships

Separate mention extraction, local resolution, cross-REL discovery, comparison and review. Extend the [Identity tests](../../tests/entity_identity.rs) with explicit off and manual modes, peer revocation mid-call and a preserved separation. Confirm no processing crosses an owner boundary without both grants.

Treat automatic Relationships as a feature in its own right. Define the typed proposal source, supported roles, source spans, evidence and verifier. Route accepted proposals through existing authorized publication and review. Until that path passes, reject automatic activation with an actionable explanation. Check that disabling it leaves manual history, Dream links and relational Observations distinct and queryable.

### 9. Shared audit, Perception, Ego and assistant Identity

Build independent eligibility and coverage for each [audit](../../crates/reliquary-memory-audit/src/discovery.rs) consumer. Bind contracts, limits and timing through [Perception](../../crates/reliquary-application/src/perception_workflow.rs), [REL Ego](../../crates/reliquary-application/src/ego_rel_workflow.rs) and [PHY Ego](../../crates/reliquary-application/src/ego_phy.rs). Keep assistant Identity drafting, approval, activation and context inclusion separate from learned summaries.

Extend the [paired audit tests](../../crates/reliquary-runtime-gateway/src/instance_perception/tests/ego_pair.rs) for neither, either and both consumers. Check one combined call when compatible and separate calls otherwise. Interrupt between handoffs and verify no missing or duplicate coverage. Re-enable the inactive list against its own backlog. Test withdrawal during review, revoked PHY access, stale Identity approval, unchanged Pins and independent context inclusion.

### 10. Retrieval, Freshness and maintenance

Deliver three independently tested changes.

- **Retrieval and context.** Bind ranking, graph exploration, temporal interpretation, agent decisions, evidence caps, tool limits and context compaction through [Root retrieval](../../src/retrieval.rs) and [Memory Context](../../crates/reliquary-application/src/memory_context.rs). Check exact and hybrid ordering, bounded traversals, approved tool calls and stable delivery receipts across edits.
- **Freshness and schedules.** Bind score and due-work policy at the accepted event boundary. Test decay, reinforcement, propagation, reversals, historical replay, idle windows, time-zone transitions and missed intervals. Viewing results earns no credit. A confirmed delivery earns its allowed effects once.
- **Storage and operations.** Expose checkpoint, retention, backup, reclamation and diagnostic settings through [maintenance](../../src/maintenance.rs) and governed operations. Verify preview leaves source hashes unchanged. Test create-only destinations, low disk, interruption, restore, retention expiry, redacted traces and required cleanup while optional inference is disabled.

## Operator rollout

### 11. Complete the operator and host surfaces

Finish the [proposed commands](runtime-configuration-spec-2026-12-13.md#operator-experience), service protocol and typed Root API. Use the same explanations in standalone setup, MCP host configuration, Hermes and Mercury. Coordinate host changes in their owning repositories. Expose field origins, running revision, blocked dependencies, backlogs, cost, provider waits and per-operation contract history. Require a fresh authorized preview for bounded reprocessing. Keep model-facing tools outside administration.

Run the same profile, protected owner and synthetic scenarios through CLI, public Rust consumer and each stock host. Compare effective policy, request digests, rejection reasons and outcome counts. Check a delegated operator sees only permitted settings. Verify unbound exports, an offline local-only profile, a profile switch, a revoked session and host restart.

### 12. Verify compatibility and release

Run the matrix below. Reconcile the endpoint inventory with provider traces and the config catalog with field-level behavior tests. Update the [configuration guide](../configured-runtime.md), [operator workflow](../operator-workflow.md), [CLI reference](../reference/cli.md), [public API](../public-product-api.md), architecture owners, host setup docs, [coverage map](../development/documentation-coverage.md) and [behavioral contracts](../development/behavioral-contracts.md) as each change lands.

| Release check | Required evidence |
|---|---|
| No-edit upgrade | Old configurations, plain and protected REL 2.1 / 2.2 and PHY 2.1, missing objects and hosted bindings. Compare policy, calls, citations, durable outcomes and reopen against step 1. |
| Mode and dependency coverage | For each system, exercise automatic, manual, off, pause and re-enable through applicable live, import, explicit and maintenance paths. Show forbidden calls and writes remain zero. |
| Contract coverage | Every inference operation has a positive case, malformed output, unauthorized evidence, bounded failure, version change and saved-work reuse or invalidation test. |
| Revision races | Competing administrators, crash before and after apply, interrupted work, changed source, owner move, stale grant, policy rollback and restore. No partial activation, stale publication or duplicate durable effect. |
| Resource and privacy guarantees | Measured peaks, per-attempt reservations, provider limits, local-only routing, safe fallbacks, no secret markers and no unintended disclosures across profiles. |
| Performance and storage | Compare unchanged defaults against the same synthetic baseline for latency, throughput, allocations, receipt growth and storage. Explain regressions and distinguish first-run costs from steady state. |

Use the locked offline commands and integration gates in the [development workflow](../development/workflow.md), including CLI, external consumer, fresh-process reopen, architecture, documentation and committed change-impact checks. Capture exact revisions, commands, exit codes and sanitized evidence in a dated acceptance record. Identify any unverified platform or host. Release only verified capabilities and keep unimplemented settings unavailable.

## Related docs

- [Runtime configuration specification](runtime-configuration-spec-2026-12-13.md)
- [Configuration reference](../configured-runtime.md) · [Roadmap](roadmap.md#active-planning)
- [Dream recovery](../architecture/owner-session.md#fixed-pool-dream-recovery) · [Shared audit and Ego](ego-implementation-spec-2026-11-27.md)
- [Live status](live-status-spec-2026-12-01.md) · [Governing service](../architecture/governance.md)

## Notes

Use generated owners, fake clocks, deterministic endpoints and disposable copies for acceptance. No real provider, real credential or source-corpus mutation is needed. Pin default fixtures before changing behavior. Keep a tested fallback to the preceding configuration revision throughout rollout.
