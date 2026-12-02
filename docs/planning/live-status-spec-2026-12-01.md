# Reliquary live status

Parent index: [Planning](./INDEX.md)

## Purpose

An operator should be able to see what Reliquary is doing for the selected REL or PHY, where work is waiting, when a retry is due, and whether any progress has been committed. Hermes and Mercury currently expose coarse or retained status. The live view takes its state from workers and schedulers. Operation references connect a failure in the live view to the diagnostic log. Prove that connection on one Perception retry with a scripted provider before extending coverage. [Operator workflow](../operator-workflow.md) · [Gateway diagnostics](../architecture/gateway.md#failure-recovery-and-invariants)

## Overview

Runtime Gateway publishes bounded, read-only snapshots of the work it owns. Root exposes the snapshot through the authenticated `Instance` for one mounted owner. Hermes and Mercury render the same fields in their existing operator surfaces and may add separately labelled capture state from their own queues. A CLI process can report the work it runs. Existing retained counts, receipts, error envelopes and diagnostic logs stay available through their current interfaces. [Public product API](../public-product-api.md) · [Current roadmap](roadmap.md)

## Live status contract

Each snapshot carries `schema_version` set to 1, `observed_at_ms`, the selected owner kind and opaque ID, `workflows`, `items`, and `truncated`. The workflow list identifies the producers available on that mount. Each item has a workflow, state, and optional stage drawn from fixed names. Optional item fields are listed below.

- The current attempt's `operation_ref`, attempt number where tracked, and a fixed route slot label where known.
- `queued_for_ms` and `stage_elapsed_ms` where the owning component observes the corresponding start. Mark provider waits explicitly. Use monotonic time for elapsed durations and wall time for display timestamps.
- `last_progress_at_ms` for the latest commit and counts when the producer has those facts from existing receipts. Label partial counts. Advance the timestamp at the existing commit boundary.
- The latest safe `DiagnosticDetail` for a retry, hold, or failure. Compute `retry_in_ms` from the scheduler's actual next eligible time. Any `retry_after_ms` in the diagnostic remains the provider's suggestion. Omit unknown values and include a zero countdown only when the scheduled time has arrived.

| State | Evidence required |
| --- | --- |
| `idle` | An admitted worker has observed that it has no eligible work. |
| `queued` | The worker or its queue has accepted work awaiting a lease or a start. |
| `running` | Work is active in a named local stage. |
| `waiting` | The stage is waiting on a known dependency, such as a provider response or delivery confirmation. |
| `retrying` | An attempt ended and the scheduler recorded a retry. Keep its diagnostic and operation reference until the next attempt starts. |
| `held` | The existing workflow stopped advancing this work until its hold condition changes. |
| `failed` | The owning operation ended in error without a scheduled retry for that run. |
| `complete` | The required write receipt has committed, or a read-only operation reached its existing completion boundary. |

For example, a scripted Perception verification request can move from `waiting` with stage `verify` to `retrying` after HTTP 429. The retry row shows the safe cause, the failed attempt's operation reference, and the actual countdown. At the next attempt it shows a fresh operation reference. The worker advances committed progress only on a successful publication or another committed stage receipt.

An authorized client shows **Unavailable** for an offline host, an unmounted owner, or an unavailable producer. A producer listed with no observations yet is **Waiting for status**. **Idle** requires the worker's own observation. A rejected status request uses the existing authorization or stale-binding error. A disconnected view clears the current counts and state or labels the last snapshot with its time and a stale indicator.

## State, authority and lifetime

- Add the Gateway projection alongside existing runtime work state. Update it at admission, phase transitions, retry scheduling and completion. Use the existing admitted work key internally. Track admitted work until it finishes or loses admission, and retain at most the latest terminal outcome per workflow on that mount. Return up to 32 rows per snapshot, preferring current work over terminal items. Mark `truncated` if the response omits rows. An active foreground turn can be read only through its authenticated principal and turn binding.
- Root checks the current `OperateRel` or `OperatePhylactery` grant and mounted owner. Read the bounded projection under a short lock, then revalidate the applicable admission and binding before return. Scope work and counts to the selected owner, including for a job that can write to both a REL and PHY. Host requests inherit the authenticated profile and principal, with the selected owner validated in that scope. An operation reference is for correlation.
- Tie updates to the scheduler's existing mount, route and work admission fences. Discard obsolete updates and clear stale projections on unmount, runtime shutdown or applicable route replacement. Revoke access as soon as the existing authority check fails. Reopening starts a new live snapshot under the current bindings. Existing durable status and receipts supply historical progress.
- Take a point-in-time read of cached runtime state. Keep mounting, work, owner writes, recall and Freshness on their existing operation paths. Use the existing sanitized diagnostics projection and operation reference in both the snapshot and the log. Serialize only the allowlisted status fields. [Managed Perception worker](../../crates/reliquary-runtime-gateway/src/instance_perception.rs) · [Diagnostic projection](../../crates/reliquary-runtime-gateway/src/diagnostics.rs)

## Implementation sequence

1. **Core and one Perception retry.** Add the projection to Runtime Gateway and one Root snapshot query for a mounted owner. Start with managed REL Perception. Capture the existing work lease and attempt reference, provider wait at a named inference phase, scheduler retry, and next committed progress. Use the scheduler's deadline and reuse its safe detail so the snapshot and log identify the same failed attempt. Preserve the existing retry policy, verification and publication fences. Exercise this path before wiring other workers.
2. **Hosted vertical slice.** Pin the diagnostics and snapshot-capable Core in Hermes and Mercury. Preserve the structured provider failure through the host adapter where its existing conversion would otherwise lose it. In Hermes, add `ui.live_status` to the signed dashboard read protocol and its schema, use the existing profile and owner binding, and surface it beside operational status. Follow the dashboard's existing rebind path when a concurrent write changes the bound cut. In Mercury, add a private native `plugins.memory.status` handler and a read hook for the selected Reliquary store. Read the already-mounted slot and validate the selected profile and owner. Mercury's current `with_selected` opens the selected store on demand, so status needs a mounted-only read. Put the result in the existing Persistent memory view. Both views poll at most once a second while visible and stop polling on close or connection loss. Clients that only support coarse status can still use their existing operation.
3. **Remaining producers and local CLI.** Reuse the projection at the PHY Perception worker, the shared audit and managed Ego boundaries, native import staging, and the processing coordinator's Insomnia, Dream, Entity-resolution and vector stages. Publish the authoritative stage from each owning path. Show host capture queue facts from the existing journal where available. Add foreground recall and Memory Context wait and delivery state to the exact authorized turn through the existing retrieval handle. Delivery and its Freshness effects belong to the existing confirmation path. For `rel process` and `rel work resume`, emit opt-in `--live-status` snapshots as a separate stderr record from the existing progress loop. Keep existing progress and final stdout JSON readable by current clients. `rel work status` and stage status continue to inspect retained state. Hosted work is inspected through its host, since a separate CLI invocation has no channel into that process. [Native import API](../../src/native_import.rs) · [Processing job API](../../src/processing.rs) · [CLI processing loop](../../cli/src/operational.rs)
4. **Document and verify the supported surface.** Update the Core API, Gateway, operator and CLI documentation and the host help where applicable. Name the available producers and how to find a diagnostic by its operation reference. Release the shared contract before dependent host pins. A v1 reader handles an unsupported capability explicitly, and the REL and PHY formats remain compatible.

## Focused acceptance

| Check | Pass condition |
| --- | --- |
| Core Perception retry | Extend the existing scripted retry fixture on a disposable REL. Observe provider wait, inject a 429, observe the actual scheduled delay and matching safe log reference, then allow the next attempt to succeed. Confirm a new operation reference and one committed result. Repeated status reads add zero provider requests. Use the fixture's synchronization around the attempt rather than relying on arbitrary sleeps. |
| Scope and restart | With that fixture, deny a different profile or ungranted owner, including a REL-only reader requesting PHY status. Switch or revoke the binding while an attempt is in flight. Its old update disappears, and reopening recovers the durable receipt without reviving a stale retry. Use a canary provider error body to check that only safe fields reach the status response. |
| Hermes and Mercury | Use the signed Hermes dashboard fixture and the private Mercury profile fixture to see the same retry fields and successful progress through their normal status paths. An unmounted host read stays unavailable and never opens an owner. A mismatched binding or non-private peer receives the existing denial. |
| Remaining coverage | Exercise one copied-source job through the shared processing path and check the CLI JSON contract with and without the flag. Exercise one Memory Context delivery and verify that only its authenticated turn can see it and status reads award zero Freshness. Use existing stage tests for receipt and publication behavior. |

The first integration gate is the Perception retry visible in both hosts with a matching diagnostic and successful commit. Completion includes the remaining producer wiring, local CLI progress, and compatibility checks above. Use scripted responses and disposable owners for all correctness checks.

## Related docs

- [Public errors and compatibility](../public-product-api.md#errors-and-compatibility)
- [Resume or recover work](../operator-workflow.md#resume-or-recover-work)
- [Memory Context retrieval](memory-context-retrieval-spec-2026-11-28.md)

## Notes

The existing diagnostic files and durable owner receipts cover troubleshooting after a restart. Operator controls and inference benchmarks are tracked in the roadmap. [Current roadmap](roadmap.md)
