# Operator workflow

Parent index: [Documentation](./INDEX.md)

## Purpose

This guide gives practical CLI procedures for creating owners, configuring routes, staging and processing sources, inspecting results, and recovering from common failures.

## Overview

The CLI is a local trusted host that opens owner paths and requests only the access required for each command. Successful one-shot commands return JSON. Errors go to stderr as JSON and exit nonzero. Commands that call models use the existing `reliquary.cfg`; no credentials belong in command arguments, reports or source files.

## Prerequisites

- Unpack the standalone release archive for your platform or build `reliquary` with `cargo build --manifest-path cli/Cargo.toml --locked`. [Releases](https://github.com/Lokee86/Reliquary/releases)
- Choose protected paths for `.rel` and `.phy` owner files and back them up with the documented verified copy workflow.
- For provider work, set up OS credential storage and route credentials in [configured runtime](configured-runtime.md). Run offline `config verify` before an import/process/query workflow.
- Keep a durable copy of the import ID printed after staging; it identifies resumable processing state.

## Connect a standalone MCP client

Run `reliquary setup` in a terminal. Choose an existing REL or create a workspace and, for a plain workspace, choose optional private PHY and read-only parent REL files. Choose the tool access, then confirm the existing model config or enter the settings needed for recall or import. Setup prints the local stdio launch configuration as JSON. Paste the `reliquary` entry into your client's MCP server settings or copy its absolute `command` and `args` fields. [CLI options](reference/cli.md#standalone-setup-and-mcp)

For a service-managed encrypted REL, enter its governing service configuration and scope ID. Run that service with its registered owners and model settings. The first tool call opens browser sign-in and reports that admission is pending. Retry after sign-in. The service owns the current policy and active registered PHY. [Standalone sign-in](architecture/governance.md#standalone-sign-in)

Start with a workspace you already use. If you have a ChatGPT or normalized conversation export, setup can stage the range you choose and print the processing and resume commands for its saved import ID. An already populated REL can be queried directly. In a fresh workspace, use the tools on your next real project and save information you want to carry forward. Connecting the MCP client completes setup. Once the history is available, ask about one of your own decisions and open a returned citation. [Import and process](#import-and-process-a-source)

## Create and check owners

```text
reliquary rel create project.rel
reliquary phy create private.phy
reliquary rel info project.rel
reliquary phy verify private.phy
```

Each create command requires a new path and returns the owner kind, fresh identity and current metadata. New RELs report `unspecified`. Existing REL 2.1 files can be opened directly. Their stored scope and original owner ID appear in `info` and `verify`. If verification reports wrong format or corruption, preserve the file and consult the configured recovery or backup procedures.

To encrypt a new personal REL, use `reliquary rel create project.rel --passphrase`. Use `reliquary rel encrypt source.rel encrypted.rel` for a verified encrypted copy of an existing REL. Both prompt for an owner passphrase. Verify the portable file with `reliquary rel verify encrypted.rel`. [CLI reference](reference/cli.md)

Use the local profile service for governed access to plain or encrypted RELs. Run the client and service under the same operating-system account. On Unix, give the account exclusive access to the profile directory. On Windows, use the same desktop session and elevation level. [Local service transport](architecture/governance.md#local-service-transport)

## Configure providers

Start with a standard local config and routes, then add protected credentials and verify:

```text
reliquary --config reliquary.cfg config show
reliquary --config reliquary.cfg config credential login-codex codex
reliquary --config reliquary.cfg config credential login-codex codex-alt
reliquary --config reliquary.cfg config credential add-api-key embedding
reliquary --config reliquary.cfg config verify
```

For an OpenAI-compatible key, `add-api-key` prompts without echo. `--stdin` reads one bounded line if a protected secret-input mechanism is needed. Avoid shell history and environment/argument expansion containing secrets. Expected result: offline verify reports selected route readiness without network activity. If a stored default route points to an ID with no credential, add that credential or replace/clear the route. `config verify --online --route embedding` is a separate explicit synthetic provider probe.

## Import and process a source

First inspect an import plan without writing, then stage it:

```text
reliquary rel import project.rel --source conversations.json --format chatgpt --start 2025-01-01T00:00:00Z --end 2025-01-03T00:00:00Z --dry-run
reliquary rel import project.rel --source conversations.json --format chatgpt --start 2025-01-01T00:00:00Z --end 2025-01-03T00:00:00Z
```

`--start` and `--end` are a required pair when selecting a half-open RFC3339 range. `--format normalized` consumes Reliquary's visible-turn manifest; its selected range is in the manifest. A dry run reports the plan and does not stage it. The stage report returns the durable `import_id`; save it.

Run the configured processing path:

```text
reliquary rel process project.rel --import IMPORT_ID --config reliquary.cfg --until ready --phy private.phy
reliquary rel work status project.rel --import IMPORT_ID
```

The pipeline reads model routes from the supplied config on each run and checks the import's accepted embedding compatibility profile on resume. `--phy` routes private work when supported. Expected result is a processing report showing completed/held/remaining work and import state. A result with `ok: false` is nonzero and must not be treated as ready.

For an existing live REL conversation queue, `rel process project.rel --config reliquary.cfg --until idle` runs Insomnia, Entity Extraction, vectors, Dream, and Entity Resolution. Use `rel insomnia run project.rel --config reliquary.cfg` to drain Insomnia alone. The `dream run` and `entity-resolution run` commands process accepted Insomnia outputs and run the preceding stages through the named stage. Both commands accept `--phy` for authorized routed outputs. Check status using `rel insomnia status project.rel`, `rel dream status project.rel`, `rel entity-resolution status project.rel` and `rel freshness status project.rel`. To manage vectors separately, use `rel vectors build project.rel --config reliquary.cfg`; vector status requires `--profile HEX`.

## Resume or recover work

When processing reports `deferred`, the `retry` diagnostic identifies the retryable failure and may include the delay. Insomnia exposes the next eligible retry time in work status. Reuse the same processing target after the delay to continue from the saved work.

Check durable state before retrying:

```text
reliquary rel work status project.rel --import IMPORT_ID
reliquary rel work resume project.rel --import IMPORT_ID --config reliquary.cfg --phy private.phy
```

If a specific held import Episode needs retry, include its `--episode` ID. Resume reloads the recorded plan rather than silently selecting a new route. A credential with the same configured identity may be renewed for the same account. If the first run was held because no PHY destination was attached, attach the authorized PHY on resume before vector work. If state is stale or conflicting, preserve the JSON error and inspect the import/status and current owner before retrying; do not stage the same source under a new ID as a blind retry.

`rel work stop` cannot signal a different process. It returns an Unsupported error because the one-shot invocation has no control channel to an already-running job. An embedding host can stop its `OwnerProcessingJob` and join it. For an active CLI job, stop its owning process through the host's process-control mechanism, then inspect durable status before resuming.

### Hosted source processing controls

In the Hermes dashboard, open **Sources → Source processing**. In Mercury, open **Settings → Persistent memory → Source processing**. Select an authorized mounted REL. **Pause source processing** closes dispatch for that REL and shows **Pausing** while admitted work yields. **Resume source processing** makes queued work eligible again. A held Episode offers **Retry Episode** after the stream yields. Retry while paused requeues the Episode for the next Resume. An action receipt confirms the gate or requeue and the live counts show subsequent work.

An interrupted enabled stream resumes from existing receipts. A deliberate pause survives restart. Capture and removal journals continue to record committed sources and source changes while paused. Apply an authorized removal after any open import epoch closes, or before staging the next import into the owner. Until the owner can accept the change, the host retains its source fence and pending removal for reconciliation. The host's source and routing checks continue to determine which captured turns can be processed or returned.

To restore, flush volatile capture into the durable outbox, stop the host and its capture writers, and copy the REL and PHY with the matching profile state. Keep owner assignments, source and removal receipts, embedding identity records and `source-processing-controls-v1/`. Verify both owners and compare their IDs, history generations and source receipt digests against the saved profile before starting a controls-capable host. Recover CVCFG access through the configured key store for its path. Use the normal host admission to reconcile pending source changes and review the controls before resuming. [Protected credentials](configured-runtime.md#failure-and-recovery) · [Recovery specification](planning/live-recovery-and-controls-spec-2026-12-01.md)

## See live work

Open **Sources → Live status** in the Hermes plugin or **Persistent memory** in the Mercury Desktop settings. Select an authorized owner or check the selected REL and active PHY. A reported wait names its dependency. A retry with a countdown is scheduled by the worker, and **Last commit** comes from committed work. An unavailable view can mean that the host or owner is offline or that the producer is unavailable on that mount.

Add `--live-status` to `rel process` or `rel work resume` for the job started by that command. Use the existing `rel work status` and stage status commands to inspect retained progress after a restart. Look up the operation reference in the diagnostic file for failures that need investigation. [CLI reference](reference/cli.md) · [Live work API](public-product-api.md#live-work)

## Read runtime diagnostics

Use the operation reference from a structured failure to find the corresponding `operation_ref` in the native service log. The Hermes plugin writes `reliquary/diagnostics.jsonl` in the active Hermes profile. Mercury writes `reliquary-diagnostics/diagnostics.jsonl` in the native gateway profile. The current and previous logs each have a 4 MiB limit.

Filter by `operation`, `phase` and `outcome` to see admission, route binding, delivery, worker retries and publication. An owner open can report full replay, exact checkpoint restore or seeded suffix replay. For provider backpressure, `retry_after_ms` is the provider hint and `scheduled_delay_ms` is the delay the existing worker chose. A delivery with `action: reconcile` awaits trusted host status. The operator can use the existing [recovery workflow](#resume-or-recover-work). [Product error contract](public-product-api.md#errors-and-compatibility)

## Search and inspect

```text
reliquary rel search project.rel --query "movement packet" --mode lexical
reliquary rel search project.rel --query "movement packet" --mode hybrid --config reliquary.cfg
reliquary rel query project.rel --query "How does the server handle movement?" --config reliquary.cfg
reliquary rel interact project.rel --config reliquary.cfg
reliquary rel memory list project.rel --limit 20
reliquary rel archive conversations project.rel --limit 20
```

Lexical search is local. Hybrid and semantic queries need a compatible configured embedding route. Interactive retrieval state lasts only for that process. It accepts query/refine/traverse/show/source/neighbors/status/new-turn/quit; `--commands FILE` reads JSONL requests, one per line. A query or display is inspection only: CLI output, piping and JSON export do not prove host consumption and do not award Freshness/accepted-use credit. Use exact inspection for revisions, provenance and source conversations when validating a result.

For a locally imported REL, publish Archive vectors with `reliquary rel archive build project.rel --config reliquary.cfg`. Pass the staging receipt's `--import IMPORT_ID` if the import remains open. Run `reliquary rel archive status project.rel` to verify that the current Archive cut has an active generation. You can then publish its lexical index with `reliquary rel archive index project.rel`. `rel search` with `--scope archive --mode hybrid` reuses a persisted index on a fresh open. The index command reports added REL bytes per generation as `added_bytes`.

## Recompute communities

```text
reliquary rel community recompute project-copy.rel
reliquary rel community recompute project-copy.rel --apply
reliquary rel community list project-copy.rel
```

Preview reports the partition for the active graph Memories. Apply recalculates on the current graph, checks coverage, and saves a Community generation. If the owner changes during the calculation, run preview again before applying. Review the size histogram and membership digest when comparing two runs.

## Manage REL dependencies

```text
reliquary rel dependency list project.rel
reliquary rel dependency replace project.rel --expected-generation 0 --dependency shared.rel
reliquary rel dependency resolve project.rel --mount-rel shared.rel
reliquary rel context inspect project.rel CONVERSATION_ID LEAF_NODE_ID --mount-rel shared.rel
```

Use the generation returned by `list` when replacing the complete direct set. Repeat `--dependency` for each direct REL and use `--mount-rel` for transitive RELs. Replacing with an empty set clears the declaration. Each process grants read access to the RELs explicitly supplied as mounts. A dependency contributes its current stored Ego synthesis when present. Dependency-bearing files use a port-aware 2.1 build.

## Create a verified maintenance copy

Copy operations prepare/verify a source plan and create a new destination. For example, first export or prepare a valid rewrite policy, inspect it:

```text
reliquary rel rewrite project.rel project-pruned.rel --policy rewrite-policy.json --dry-run
reliquary rel rewrite project.rel project-pruned.rel --policy rewrite-policy.json
reliquary rel verify project-pruned.rel
```

Expected result is a separate verified file with reported retained history. Existing destinations are never overwritten. If destination collision occurs, choose a new path; do not delete a prior destination automatically. Reconcile accepts two sources and a new destination. Quiesce writable users before maintenance and verify the resulting file after reopening.

## Change processing settings

Back up CVCFG and upgrade its readers before the first policy apply. Follow the [policy command sequence](reference/cli.md#runtime-policy-commands). Preview each affected owner, check the inherited modes, run synthetic tests and apply the reviewed digest. Restart long-lived hosts or rebind their runtime. Reopen with `config show --effective --owner ID` to confirm. If interrupted Dream work reports an incompatible attempt, preview the last compatible revision and roll back before resuming. Rollback preserves the history and previously accepted data.

## Migrate existing Memories from another platform

This draft supports preview and bounded staged-copy evaluation of foreign Memory admission instead of inventing synthetic conversations. No active-owner adoption or source replacement is implemented. The first adapter supports [Mem0 OSS get_all results](https://docs.mem0.ai/cookbooks/operations/support-inbox) and the equivalent Platform records. Export the results from the source installation yourself using scoped, read-only API calls; the read-only Reliquary preview makes no source API or inference request. Retain original export files and fetch all pages if appropriate.

| Source | Available external data | Current Reliquary migration coverage |
| --- | --- | --- |
| Mem0 | [Stored Memory results](https://docs.mem0.ai/platform/quickstart) include a stable ID, text, user/agent/app/run scope, timestamps, categories, actor/role attribution and metadata. | Read-only preview plus explicitly staged-copy processing: foreign admission, remaining classification, Entity coverage/reconciliation, rebuilt destination vectors, Dream, foreign ordinary Perception and foreign Ego. No active adoption, foreign relationship publication, Identity claims or linked individual erasure. |
| Honcho | [Conclusion APIs](https://honcho.dev/docs/v3/api-reference/endpoint/conclusions/query-conclusions) expose IDs, observer/observed peer, level, creation and source conclusion/message IDs; [messages and sessions](https://honcho.dev/docs/v3/documentation/core-concepts/architecture) have separate scope. | No adapter yet. A future importer needs explicit peer and session visibility mapping and distinction between conclusions and evidence; do not flatten observer relationships or invent unavailable source citations. |
| Hindsight | [Memory-list, document transfer and bank APIs](https://api.hindsight.vectorize.io/docs) expose bank-scoped units, documents and graph endpoints. | No adapter yet. A future importer needs bank/project mapping, source-document links and exact memory/observation type semantics; don't assume compatible vectors. |

Create destination owners first or choose existing owners explicitly; the command never creates or replaces a destination implicitly. Save the Mem0 response's results array (or its object containing results) as a local JSON file. A mapping is required; its stable namespace identifies one source account/installation across repeated exports and pages, not each export date.

~~~json
{
  "source_namespace": "example-mem0-installation",
  "source_flavor": "oss_v3",
  "private_user_id": "example-user",
  "project_memory_ids": ["project-record-1", "project-record-2"]
}
~~~

The operator attests that the source user ID belongs to the chosen private PHY and that every listed non-user-bound Memory may enter the chosen project REL. Mem0 user-bound records can only enter that exact selected PHY, even if also listed in the project allowlist. Unknown users, ambiguous user scope, user-attributed records and private markers lacking an exact user mapping are left unmapped. A non-user-bound record requires positive per-ID project selection; agent/run scope is not automatically deemed shared. Declare source_flavor as oss_v3 or platform_v3 only for the corresponding verified source. The Platform get-all/history API returns session_id where search uses run_id; only that flavor normalizes the alias, rejects conflicting dual values, and retains both originals. OSS inventory requires an explicit oss_v3 flavor. Run separate mappings and destinations for independent projects. Keep the namespace constant for the same source and treat movement between owners as a separate governed operation.

~~~sh
reliquary rel migrate project.rel --format mem0 --source mem0.json --mapping mapping.json --phy personal.phy --dry-run
~~~

Preview is the default and uses read-only mounts. Review source IDs, proposed owner and Memory IDs, source labels and unmapped fields. The planned count is not an import-ready count: preview never writes. The report also exposes existing foreign cohort, Entity/Dream status and source-reported audit receipts when the identical cohort is found. Input is bounded to 32 MiB and 10,000 records; reports contain sensitive IDs and should stay with their corresponding owners. Preserve the original source export. Foreign provenance and authority will be admitted separately; source role/attribution never proves native user authority. Creation dates do not establish event time.

### Explicit staged-copy evaluation (draft; not active adoption)

Before writing, inspect the preview and resolve unsupported/unmapped/conflicting records. Supported source exports are planned automatically into deterministic per-destination cohorts of at most 125 Memory records and 32 KiB of Memory text; source IDs are sorted before greedy partitioning. Destination vectors are further published through the native 64-row vector batch limit. One oversized Memory is explicitly held while healthy cohorts continue, pending support for chunked foreign audit of a single large Memory. Foreign relationship adjudication remains unsupported, not silently discarded.

~~~sh
reliquary rel migrate project.rel --format mem0 --source mem0.json --mapping mapping.json --phy personal.phy --stage-rel staged-project.rel --stage-phy staged-personal.phy

reliquary rel migrate staged-project.rel --format mem0 --source mem0.json --mapping mapping.json --phy staged-personal.phy --apply --staged --accept-linked-erasure-hold --as-of 2026-12-30 --config reliquary.cfg
~~~

The first command creates and verifies separately named 2.3 copies, refusing existing output paths. It does not alter the original REL/PHY. The second command explicitly requires staged 2.3 owners, validated with read-only opens before opening writers. It uses the configured owner-specific decision, Entity, Dream, embedding, Perception and Ego routes. No source vector is admitted. For PHY Ego, the CLI conservatively uses UTF-8 byte count as a summary token budget upper bound; it does not claim measured tokenizer counts. Larger summary compression is held for later implementation.

The acceptance flag is material: linked or derived foreign Memory cannot yet be individually erased after Dream or audit (even Dream promotion alone produces a derived revision). This is only a disposable evaluation copy, not authorization to replace the live owner. Preserve the original and do not promote or externally publish a staged owner until the joint source+derived erasure contract is implemented. The retained originals can never be replaced automatically by the migration commands.

Rerun the staged command to resume durable progress. Original per-source cohort membership is durably assigned before admission, so reordering or overlapping later exports cannot create a second membership for the same source. A prior cohort resumes from retained birth bodies/receipts and exact source rows in the current export. If a still-pending member is absent from the current export and the owner has no retained body, that cohort is explicitly held until the source is supplied; independent healthy cohorts continue. Classify only a genuinely missing record directly before durable receipt/birth, not an all-export speculative model pass. Changed source identity, scope, unsupported fields, unresolved classifications or Entity ambiguity, unsupported graph lookups, or validation holds require operator review. A held batch returns nonzero with the other completed outcomes and retained progress. No fabricated phase completion. Foreign Perception currently evaluates ordinary source-reported observations only, not relationships. Foreign Ego evaluates separate REL topic points or PHY source-reported summary paragraphs. These are visible in a subsequent read-only preview under foreign_audits, with exact Memory revision/body, receipt digest and UTF-8 byte citation spans. They never enter native Observation/Relationship/Ego/Identity stores or grant native direct authority.

### Foreign semantic migration contract

| Source | Available evidence | Planned action |
| --- | --- | --- |
| [Mem0 OSS v3](https://github.com/mem0ai/mem0/blob/main/mem0/memory/main.py) | Current Memory results; backend entity rows containing id, payload.data, payload.entity_type, payload.linked_memory_ids, and user_id/agent_id/run_id. The SDK writes entity rows on a best-effort basis; absence of a row is not proof of no entities. | A local normalized envelope may include oss_entity_rows alongside results. Preview checks exact scope and unique literal UTF-8 mention spans. OSS returns syntactic labels PROPER, QUOTED, TOPIC, IDENTIFIER; these are not Reliquary semantic Entity kinds. A first-time kind/identity decision may be needed once per distinct source entity, even with a verified anchor. A candidate span is not a settled native resolution. Reconcile against retained entities; only missing/ambiguous material requires extraction/resolution. Even a present sidecar does not establish full mention coverage. The bounded missing-mention helper supplies exact known anchors to the extractor, accepts only additional non-overlapping spans, exposes overlapping alternatives as ambiguity and never converts nonliteral links to synthetic spans. A regression covers an Alice link with an additional Bob mention; the known anchor is retained without re-extraction. The implemented foreign Entity path binds each exact source-ID mapping and evaluated decision to the owner receipt before actual mention publication. Subsequent exact links to the same accepted source ID reuse the destination Entity without another resolution; a prior interrupted intent resumes without re-evaluation. A distinct coverage receipt records retained known, discovered, and overlapping anchors; overlap holds are explicit and stage readiness requires all retained and discovered exact anchors to have accepted resolution outcomes. Foreign-only Entity identities cannot serve as native direct Identity evidence. Missing inventory requires extraction. |
| [Mem0 Platform v3](https://github.com/mem0ai/mem0/blob/main/docs/platform/features/graph-memory.mdx) | Built-in graph; documented get-all response does not export graph inventory and relations is empty. | No entity reuse claim for ordinary Platform results. Extract/resolve unless a separately verified entity export becomes available. |
| Legacy Mem0 | Previous graph backend and relations response; edges may not identify exact Memory text anchors. | Not implemented. Preserve source relations as evidence only until their owner and text anchors are verified. |
| Mem0 vectors | Source vectors may attach to stored text, not Reliquary title+body. | Always discard source vectors; rebuild under destination profile. |

Owner admission contract: a durable typed foreign-source receipt binds source namespace, source record and revision/lineage IDs, source evidence digest, mapping, exact Memory body, classification evidence, owner and admitted principal. Original labels, source IDs, timestamps and foreign attribution are preserved, not treated as native assertion authority. Never invent an Archive Episode, direct user authority, or terminal Insomnia receipt. Exact genuine source messages, if available, may be archived separately with their real identity; no additional Insomnia processing is implied by the foreign Memory import. Records with unsupported expiration, lifecycle or missing provenance stay blocked until handled explicitly.

The native validate_native_import_memory fence demands an archived Episode, completed Insomnia work, and immutable grouped birth. The separate foreign cohort verifies source membership and receipt-backed birth; remaining stage contracts must verify exact memory-to-entity mapping, processing cuts and checkpoints. This must not loosen the native fence. The approved design uses distinct foreign authority, keeping unknown authority unknown, and conservative eligibility for Ego/private user evidence. The cohort reports actual member, pending receipt/birth and admitted birth counts. Remaining workers must publish checked stage proof rather than fabricate completion. The planned stage order:

1. Validate and classify source: map known categories independently from Memory type (e.g. health type, food_preferences and constraints categories). Preserve all labels. Unmapped or conflicting labels and temporal classification are eligible for the internal narrowly scoped decision helper only where evidence permits; it retains exact source spans and never changes known labels. Preview never calls it. Unknown authority must not be inferred from labels or role alone.
2. Foreign admission (internal implementation): optionally create a verified 2.3 staged copy, open the owner-local foreign cohort and publish classified source-derived candidates as extracted Memories with explicitly unknown foreign authority, no synthetic Episode or false Insomnia completion. A durable receipt precedes the body/Memory birth; interruption resumes that same receipt. A cohort is bound at acceptance to its exact physical local activity coordinate (REL Archive version and turn, or PHY settled ordinal; zero is valid). Replays verify the original prefix and retries must not reanchor it. An independent REL Freshness baseline carrier binds the original cohort and receipt digest and enrolls the foreign birth without marking admission or Dream complete; PHY retains its own settlement coordinate, not a synthetic REL clock. Existing owner formats are unchanged by preview. The old reader refuses 2.3 rather than silently interpreting foreign facts as native evidence.
3. Entity extraction/resolution (internal governed implementation): reuse verified anchored source evidence where safe; reconcile against destination Entity state using the existing evaluated mention workflow on the first unmapped source ID or genuinely missing/ambiguous anchor. Exact subsequent source IDs reuse accepted mappings without inference. The owner verifies the prior intent and actual physical mention publication, and coverage/decision receipts define stage readiness. Nonliteral links remain foreign evidence; overlapping additions and ambiguous evaluated mentions stay held for adjudication. Entity names alone are not proof of identity. Cross-owner links are never published by the source mapping.
4. Build all destination embeddings (internal cohort-gated vector preparation, commit and actual profile-mapping readiness implemented). Existing destination-compatible exact-body mappings can be reused, but no source vectors are imported. Dream now executes internally through its ordinary classifier/verifier and evaluated batch publication against a pinned foreign frontier, requiring destination-compatible vectors and completed Entity coverage. A distinct settled receipt validates the actual batch and lifecycle result at its physical owner-local activity cut (including zero in an empty REL/PHY). An empty eligible frontier performs ordinary extracted-to-knowledge promotion without unnecessary inference; a published batch interrupted before settlement resumes its receipt without repeating model calls. The native Archive-turn coordinate and proof remain unchanged. Foreign source timestamps are provenance, not a synthetic Archive turn or a substitute for the local activity proof. The proposed foreign freshness enrollment must preserve the original cut across retries; no native direct-memory lifecycle authority, credentials or supersession may result from foreign evidence.
5. Ordinary Perception and foreign Ego run against eligible settled foreign evidence using actual discovery, synthesis and verification contracts. A separate receipt family binds the exact owner-local Memory/Graph cut, full eligible source exposure, source receipt digests, verified outputs, and model route identity. The REL topic-point and PHY summary-paragraph pathways remain explicitly foreign; no native user identity or credential assertion, relationship publication, or cross-REL Identity run is implied. Incomplete or rejected verification leaves the stage held, not complete.
6. Publish per-stage receipts, independently closable/retryable, including exact before/after counts, blocked rows and provenance. A duplicate source import must reconcile by receipt, not overwrite existing owner history.

Read-only planning, a bounded native Decision-choice classification worker with deterministic exact source spans, Entity coverage/reconciliation, canonical source receipt codecs, owner-local admission and replay, receipt-backed Freshness, rebuilt vectors, Dream and the supported ordinary foreign audit paths are implemented for staged copies. Configured orchestration automatically schedules bounded disjoint cohorts and resolves exact overlap/resume through the durable membership index. Full foreign relationship/Identity workflows, ambiguity adjudication, foreign audit slicing of a single oversized Memory, broader provider/model acceptance, and linked source-derived erasure remain unfinished. An internal separate retirement intent and verified transformed-copy pruning path covers unlinked original foreign Memory births. It checks the exact original owner/source/body/revision/receipt and admitted cohort operator before a terminal tombstone. Erasure rewrites the source receipt to a canonical hash-only immutable witness (original receipt digest, source fingerprint, owner/Memory/body/cohort identity) validated by the existing body/tombstone maintenance manifest and retained birth history. No raw source labels, metadata, actor IDs, timestamps or mention/classification spans remain in that receipt. The existing transform preserves the original source copy until independently removed by its authorized operator; this is not secure deletion of the old copy. Linked or derived revisions and retained Entity/Graph/Observation/Ego evidence remain fail-closed: native retirement is unchanged, and the current maintenance architecture cannot compose separate Memory and Entity prunes because repeated destructive transforms are forbidden. A joint verified multi-domain retirement/erasure contract is required before active adoption; source-derived entities and identity projections must be withdrawn or erased when no independent eligible evidence remains. Native direct claim, Entity and Identity paths cannot treat foreign receipts as native source authority. No model, embedding, Archive, Insomnia, Dream, entity, Perception, Ego or Identity operation is executed by the preview.


## Related docs

- [CLI reference](reference/cli.md)
- [Configured runtime](configured-runtime.md)
- [Public product API](public-product-api.md)
- [Gateway architecture](architecture/gateway.md)
- [Switchboard architecture](architecture/switchboard.md)
- [Operational CLI evidence](public-api-cli-operational-verification-2026-11-07.md)

## Notes

CLI behavior is implemented in `cli/src/` and exercised by `cli/tests/cli.rs`, `cli/src/operational_tests.rs` and `cli/tests/g4_corpus.rs`. These tests support command behavior but do not establish provider quality or a product-wide readiness claim. Current route, owner and command contracts are linked from the [reference index](reference/INDEX.md).
