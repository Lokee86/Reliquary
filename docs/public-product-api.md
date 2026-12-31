# Public product API

Parent index: [Documentation](./INDEX.md)

## Purpose

This guide describes the supported Rust consumer surface exported by the `reliquary-memory` package and the security boundary around it.

## Overview

Root exports opaque owner handles, product workflows, immutable read values and trusted-host interfaces. It does not export mutable Container or store handles. The executable CLI is a separate crate and depends on Root, rather than reaching into implementation crates.

Governed admission checks the profile's active PHY and owner grants for plain and encrypted RELs. The service supplies the key when its registered owner is encrypted. Core also lets an owner unlock a portable REL directly with a passphrase. [REL encryption](architecture/storage.md#rel-encryption) · [Profile governance](architecture/governance.md)

Core opens REL 2.1, REL 2.2 and PHY 2.1. `OwnerInfo.format` reports the version read from the active container. `Rel` and `Phylactery` expose identity, path and `OwnerInfo` for current owners. `OwnerId` is a 16-byte identity displayed as 32 hexadecimal characters.

`Rel::create(path)` requires a new path and allocates a fresh owner ID. The new 2.2 header uses `Unspecified`. Opening or verifying an existing REL reports its stored `Unspecified`, `Organization`, `Project`, or `Connection` value and original owner ID. Hosted authority comes from the authenticated principal's owner grants.

`Gateway::mount_owner_path` admits the selected current owner once and returns its ID. Supply the previously reviewed or registered ID when it is known. Core checks it and the requested file kind on the same leased handle before registering the mount. A detached owner snapshot and a subsequent trusted mount remain independent.

Use `Gateway::mount_shared_phylactery_path` when independent trusted host profiles need to share the same PHY. Each host separately grants access to the registered owner. Reads acquire shared file leases and writes acquire exclusive file leases for the operation. Each open checks the owner and the admitted history generation. Coordinate maintenance with every host that uses the shared file.

`Rel::read(path, operation)` lends the callback an opaque `RelRead` for metadata, conversation listings, and Memory history. Core holds a shared lease through the callback and can use a verified checkpoint to serve historical payloads on demand. `Rel::open` provides an owned, detached snapshot. `Rel::verify` performs a complete audit.

`Rel::create_with_passphrase` creates a new encrypted owner. `Rel::open_with_passphrase` returns a verified unlocked owner, and `Rel::read_with_passphrase` uses the scoped reader. A trusted host can mount that owner or use `Gateway::mount_rel_with_passphrase` to open it directly on a read or write lease. `Rel::encrypt_copy` publishes a verified encrypted copy of a plain REL at a new path. The source and destination share its stable owner ID and logical history.

A trusted host can release a read-only PHY mount through `HostAdmissionControl::detach_read_only_phylactery(owner)` after draining its requests. The operation leaves other mounts available. Host credential revocation and owner selection remain explicit lifecycle steps.

For an Ego PHY switch, the host stops the managed worker and calls `HostAdmissionControl::quiesce_writable_phylactery(instance, owner)`. The instance must come from the same admission and have `OperatePhylactery` for that owner. The Gateway checks that the writable mount has no active worker lease before releasing it.

## Getting started

Prerequisites: depend on the workspace's `reliquary-memory` package and create a path for a new owner. In a trusted host, create and mount the owner, install a credential binding with only the required grants, then authenticate an `Instance`:

```rust
use reliquary_memory::{
    Gateway, HostCredentialBinding, OwnerGrant, ProductError, Rel, TrustedHostAdmission,
};

fn trusted_host_example(token: String) -> Result<(), ProductError> {
    let rel = Rel::create("project.rel")?;
    let gateway = Gateway::new();
    let owner = gateway.mount_rel(&rel, true)?;
    let admission = TrustedHostAdmission::new([
        HostCredentialBinding::new("operator", token.clone(), [OwnerGrant::ManageRel(owner)]),
    ]);
    let (requests, _revocation) = admission.install(&gateway)?;
    let instance = requests.authenticate(&token)?;
    let management = instance.workspace_management(owner)?;
    let _health = management.health()?;
    Ok(())
}
```

The host passes a credential loaded from its protected configuration as `token`; the example takes it as a function argument so the snippet remains compilable without inventing a host secret-store API. Do not pass the token as a CLI argument, serialize it into requests, or log it. Grants are bound to owner IDs and REL/PHY kinds. `ManageRel` is the management grant; `OperateRel` and `ViewRel` are narrower operation scopes. PHY supports view and operate grants, not REL management. Read-only mounts cannot be used for writes. Revocation fences authorized operations, including publication boundaries.

For an encrypted REL, `Rel::protected_info` reads the owner and key IDs. A managed REL also reports its governing profile. `ProtectedRelInfo::is_passphrase_protected` identifies the portable unlock path. The header is routing information. An unlock verifies it before admitting owner history.

`GovernanceIpcEndpoint::for_profile` derives the native control address from an existing trusted profile directory and its expected profile ID. Desktop clients bind a `CompanionOAuthLoopback` before requesting sign-in. The listener receives the provider's code and state for completion by the service. [Profile governance](architecture/governance.md)

The local service operator uses `GovernedService::backup_profile` and `GovernedService::restore_profile` for create-only profile recovery. Inspect the pending policy with `restored_profile_policy` and approve its revision with `review_restored_profile`. [Protected profile backup](architecture/storage.md#protected-profile-backup)

## API families

| Family | Root entry points | Contract |
| --- | --- | --- |
| Owners | `Rel`, `Phylactery`, `OwnerInfo`, `OwnerId`, `OwnerKind`, `OwnerScope` | Create/open current files, obtain stable owner identity and inspect verified metadata. Wrong-format input fails admission. |
| Admission and lifecycle | `Gateway`, `TrustedHostAdmission`, `HostCredentialBinding`, `OwnerGrant`, `Instance` | Mount owner files, authenticate a host principal, issue scoped capabilities, revoke credentials, and quiesce/reopen through product lifecycle operations. |
| Import and processing | `NativeImportPlan`, `ProcessOptions`, `OwnerProcessingJob`, `Instance::stage_native_import`, `Instance::start_processing`, `Instance::process_and_drain`, `Instance::start_import_entity_resolution`, `Instance::start_import_processing_unattended`, `Instance::resume_saved_import_episode` | Stage source data and run named processing through the supplied runtime. Durable progress and source identity are queryable. Full processing resume keeps the accepted embedding profile while using the current model routes. Unattended native processing waits across bounded Insomnia batches and durable retry delays; held work prevents later import stages. Explicit saved-only Episode reconciliation performs no new inference or subsequent stage and requires the configured checkpoint model, exact admitted evidence and authorized destination. | A registered governed copied import uses this drain under its existing durable pause/resume authorization; an authentication or authorization refusal survives a cold reopen and requires explicit corrective action.
| Inspection and management | `InspectionQuery`, `InspectionCursor`, `WorkspaceManagement`, `MemorySummary`, `MemoryProvenance` | Bounded, cut-bound owner reads and supported user-origin mutations; stale cuts and unauthorized owners are explicit errors. |
| Cross-REL Entity identity | `WorkspaceManagement::list_entity_identity_pairs`, `compare_entity_identity`, `inspect_entity_identity` | Core discovers pairs, records judgments and revisits them when evidence changes. A caller can also request a specific pair. Publication requires `ManageRel` on the recording REL and read access to the peer. Listing and inspection require both read grants. |
| Retrieval | `Instance::has_active_vectors`, `search_archive_vectors`, `search_archive`, `search_archive_hybrid`, `search`, `begin_retrieval`, `memory_query`, `refine_query`, `traverse_graph`, and prepared delivery/recovery methods | Authorized read-only vector presence for host metadata binding; passive search, decision-driven retrieval, inspection and confirmed host use remain distinct. A query or displayed result does not assert use. |
| Host work | `ConversationQueue`, `ContextView`, `AuthorizedContextCheckpoint`, `ExternalHostSource`, `TrustedProjectSource`, `TrustedHostAdapter` | Host-facing queue, context, source and exact handoff protocols, with durable evidence and explicit recovery. |
| Maintenance | `plan_rewrite`, `execute_rewrite`, prune/reclaim/repair/reconcile operations | Plan and verify create-only copies; they do not replace an existing destination. Quiesce writable owners before copy maintenance. |
| Configuration | `ReliquaryConfig`, `ConfiguredRuntime`, `ModelRoute`, `CredentialId`, `SecretString` | Open or prepare `reliquary.cfg`, validate offline route bindings, protect credentials through Switchboard. |

This table is an orientation map, not a complete list of every public value. Rustdoc for the built version is the exact method signature reference; CLI callers use the [CLI reference](reference/cli.md).

## Vector and hybrid Archive search

`Instance::search_archive_vectors(owner, profile_id, query, limit)` searches the accepted Archive generation for a compatibility profile in a mounted REL. It requires REL view access. Pass the embedding's `CompatibilityProfileId` and a query with the same dimensions, finite values, and nonzero norm. The limit accepts 1–128 hits. An absent active generation returns `Unavailable`.

`ArchiveVectorSearch` returns the profile, generation, and source Archive version. Each hit has a stable fragment ID, its row ordinal in the generation, and a cosine score. Hits are sorted by descending score and ascending ordinal for ties. Scoring reads the accepted packed vectors and makes no provider calls or durable writes.

`Instance::search_archive(owner, text, options, runtime)` runs hybrid search using a configured query embedding compatible with an active Archive generation. `Instance::search_archive_hybrid(owner, profile, text, embedding, limit)` accepts a qualified embedding from the caller. Both require REL view access and apply the existing hybrid weights to fragment text and exact cosine scores before applying the result limit. Results include the generation and source cut, the number of fragments with readable text, and each hit's conversation and node range. Passage hits also carry the parent fragment ID and zero-based UTF-8 byte offsets in their first and last source turns. The start is inclusive and the end is exclusive. Fragments with text beyond the evidence bounds or unavailable content can still match their accepted vectors. A matching persisted lexical index is reused after reopen. A mounted generation with no valid record builds the shared index on its first query with lexical terms.

`Instance::publish_archive_lexical_indexes(owner)` requires `OperateRel` and a writable mount. It prepares and publishes one sealed index per active Archive generation. The result reports profile, generation, and added REL bytes per index. Each index commits independently, and retrying a committed generation reports zero added bytes.

`SearchMode::Semantic` for passive Memory search uses global exact ranking within the active embedding profile. The result reports `semantic_routing = "global_exact"`.

## Temporal search

Pass a checked `TemporalFilter` with the `Source` or `Mentioned` basis. Use `TemporalFilter::new` for signed Unix nanoseconds or `TemporalFilter::from_rfc3339` for offset-qualified bounds. The end is exclusive. Resolve relative query wording in the caller's calendar zone and pass the resolved bounds with the topical query.

- `Instance::search_temporal` supports lexical, hybrid and global exact-semantic Memory search. It filters accepted Memory source timestamps or grounded Chronos evidence before ranking and limiting, then returns the ordinary search result, applied window and matching evidence for each hit. Lexical search needs REL view access and runs locally.
- `Instance::memory_query_temporal` starts an agentic query with a date window. Refinement, traversal and prepared delivery inherit that window. Start a new query to change or clear it. Inspection and previews are read-only, and approved consumption follows the existing confirmed-use protocol.
- `Instance::search_archive_temporal` uses a compatible query embedding. `Instance::search_archive_hybrid_temporal` accepts a qualified embedding from the caller. Both project dated evidence from turns on the accepted fragment path. Mixed fragments rank by eligible-turn lexical evidence, and their remaining turns are context.

Source time refers to the accepted source timestamp. Mentioned time refers to the phrase and precision resolved against the original body and source time. [Temporal search specification](planning/temporal-search-spec-2026-11-23.md)

## Host-admitted chat retrieval

`Instance::begin_chat_retrieval` binds an inspection controller to the current authenticated Instance, REL and host turn. A Memory result carries a search ID and a result ID. The host confirms the subset it can disclose after checking the source. Refinement takes the current search ID and IDs from the last disclosed result. Traversal also takes that result's ID. Both validate the current owner cut.

`ChatRetrieval::search_chat_archive` requires a time reference that Chronos can resolve in the supplied calendar zone. The controller returns the normalized filter and opaque references to exact fragments. The host can preview those fragments, check their copied-source receipts and accept the subset it returns. Follow-up Archive and Echo reads resolve only accepted references against the same owner and unchanged cut. The trusted user-command path uses the standalone Archive APIs with an explicit owner grant. It does not extend a model turn's search mode.

`ChatRetrieval::accept_typed_memory_result` accepts the Memory IDs and exact Observation citations returned from one pending result. Core rechecks the Observation cut and current standing at disclosure and excludes confirmed Observation revisions from subsequent refinement in the turn. Memory-only callers can continue using `accept_memory_result`. Graph traversal still takes disclosed Memory IDs. Inspect-mode acceptance keeps turn-local authorization and leaves durable Freshness receipts to the trusted delivery path.

For a turn with active private recall, the trusted host creates an `ActivePhyRecall` for the profile's current PHY and uses `Instance::begin_scoped_chat_retrieval` or `Instance::begin_scoped_retrieval`. Pass the REL in scope when there is one. Core requires read grants on each owner. Before switching the active PHY, call `invalidate` on the previous binding and start new turns with the replacement. Every clone of the previous binding becomes stale.

Scoped ordinary recall ranks settled PHY Memories, current verified PHY Observations, and eligible REL results in one hybrid list. When the source REL is mounted and readable by the Instance, Core omits routed PHY Memories that cite a removed turn before applying the ranking and result limit. Core also rechecks those sources before disclosure and recovery. The limited query methods cap the ranked list before host selection and exact delivery. The `ranked` references identify exact Memory revisions and bodies or Observation citations in result order. Use each Memory's `owner_id` for source checks. A scoped chat host uses `accept_scoped_memory_result` with the exact disclosed references and `validate_scoped_memory_result` when rechecking disclosure. Scoped refinement and traversal take previously disclosed Memory IDs in `owner_id:memory_id` form. Archive reads use the turn's REL. Only confirmed selected REL Memories are eligible for a durable Freshness receipt. A PHY-only selection can be delivered from an authorized read-only mount.

The local performance benchmark exercises scoped recall and confirmed delivery while a scripted Dream pass is running. [Local performance workflow](../tools/local-performance/README.md)

### Memory context retrieval

`Instance::begin_memory_context_turn` binds the authenticated receiving agent to one turn and the currently admitted REL and PHY. Use `retrieve` for general memory questions. Retrieval produces an opaque result ID. A previously delivered package may seed an investigation when the host resolves its locator from the authorized conversation. Core revalidates each reference. It supplies the Context Agent with the original position and text of each prior claim whose cited sources all reopen. When earlier evidence has become unavailable, the investigation receives a gap alongside any sources that are still eligible. A turn with an empty evidence set requires a scoped Memory or Archive search before the agent can declare evidence or report gaps.

A Context package carries the material uncertainties recorded at declaration. Claims cite evidence that the agent inspected during the investigation. A reference can be offered for an exact follow-up before its contents have been inspected.

`Instance::memory_context_availability_notice` probes the primary REL, the trusted host's connected RELs and their granted parents, and the active PHY. It samples candidates across owners through the existing relevance decision. The notice lists only RELs with approved evidence, using supplied labels or owner IDs. A PHY-only match gets the generic notice. The probe is read-only and earns no delivery credit. `MemoryContextTurn::availability_notice` is available for callers that want a generic signal within their bound turn scope.

`projection` returns the checked content for the final host request. `prepare_delivery` binds the projections that actually fit that request and returns a stable operation. The host persists its status and calls `resolve_delivery` after model receipt. A confirmed package unlocks exact Archive, Echo, Memory and anchored Graph reads for that turn. The REL writer awards eligible Memory content once per receiving turn. `already_delivered` lets a host replay a revalidated same-turn projection without registering another handoff. A resumed turn resolves its trusted retained operations before preparing new deliveries. [Implementation specification](planning/memory-context-retrieval-spec-2026-11-28.md)

Governed turns use the same Context controller through their profile service. The service binds the controller to the attested host session, active PHY and individually permitted REL owners. It rechecks policy before releasing a projection or accepting a delivery receipt. [Governed memory context](architecture/governance.md#governed-memory-context)

A governed delivery operation retains its `stable_id` and `payload_digest`. The profile service seals its payload for host storage. Keep that payload opaque and return the operation unchanged when reconciling a confirmed delivery. [Governed memory context](architecture/governance.md#governed-memory-context)

### Standalone tool operations

`Instance::begin_context_inspection` runs Context over an admitted primary REL, optional active PHY and mounted parents. It returns structured claims, gaps and owner-qualified source references. A caller can resolve a known `ContextSourceReference` directly using the same range, revision and source-visibility checks that protect hosted evidence. Previous packages can supply validated references for a later inspection. Inspection responses carry no confirmed-use receipt. [Context inspection](../src/retrieval/memory_context/inspection.rs)

`StandaloneOperation` shares inspection, open-scope exact reads, direct Memory saves and Pin controls between the local CLI and governing service. The caller selects scope through admission. Tool inputs identify the authorized owner and source, and the service checks current policy before disclosure or publication. `Instance::save_timed_memory_at_cut` writes a REL or active PHY Memory through the checked owner writer. The first successful request sets the original time and an exact replay uses that time from the original mutation record. [CLI transport](reference/cli.md#standalone-setup-and-mcp) · [Governed access](architecture/governance.md)

## Checked user-origin Memory mutations

These mutations require a mounted REL `Instance` with `ManageRel`. The caller first obtains an `InspectionCut`; a cut binds the owner and history generation plus the current Archive, Memory, Perception, Relationship, Graph, and Community versions. A new request must match the current cut at publication. Request identity is derived from the operation, authenticated principal, and caller request ID; its receipt is recorded in the specific owner history. Exact retries replay where the operation supports replay. Reusing an ID with changed evidence or a stale cut is rejected according to that operation's contract.

### Create

`WorkspaceManagement::create_memory_at_cut(expected_cut, request)` accepts a `CreateMemoryRequest` with `request_id`, `title`, `content`, `category`, `memory_type`, and `created_at_ns`. Its `CreateMemoryReceipt` contains the resulting `MemorySummary`, the post-commit cut, and `created` (false when the exact prior effect was replayed). The stable request is accepted within the same owner history generation; the request payload cannot be changed under that ID.

### Correct and retire

`correct_memory_at_cut(expected_cut, request)` takes a `CorrectMemoryRequest` containing the stable request ID, target Memory ID, expected revision and body ID, replacement title/content, and creation timestamp. The operation publishes an immutable successor and records the original's supersession/lifecycle effect in one owner commit. `CorrectMemoryReceipt` identifies the original ID and revision, the replacement summary, resulting cut, and whether it was created or replayed. Stale revision/body evidence, a changed cut, or conflicting reuse of a request ID fails before publishing a different effect.

`retire_memory_at_cut(expected_cut, request_id, request)` accepts a `MemoryRetirementRequest` that binds the owner, original Memory ID/revision/body ID, successor ID/revision/body ID. It verifies the archived supersession and reference-closure conditions before writing a terminal tombstone. `RetireMemoryReceipt` returns the tombstoned Memory ID, tombstone revision, Memory version, resulting cut, and whether this call retired it. Missing, terminal, stale, or inconsistent evidence is rejected; retirement does not erase prior history.

### Associate or unlink

`change_memory_association(expected_cut, request)` accepts a `MemoryAssociationRequest` with principal-bound `request_id`, source and target IDs and revisions, action (`Link` or `Unlink`), and optional expected edge ID/revision. The source and target must be distinct and current at the accepted cut. The supported user-origin association is a directed Topical edge; an unlink must identify the exact edge revision. A successful `MemoryAssociationReceipt` contains the resulting edge, cut, and `replayed` flag. Unlink is recorded as an inactive user edge, so Dream processing cannot silently restore the user's removed association. Stale endpoint/cut evidence, mismatched edge identity, and changed request reuse are conflicts or stale errors rather than implicit updates.

## Explicit Memory requests

Hosts expose `create_memory` with an empty argument object when a live chat turn carries authenticated source admission. The tool reports `pending_source` after the host records the request. Use `Instance::prepare_memory_retention` with the current REL, a stable host turn key, and the eligible PHY when present. Keep the returned binding with the original turn.

For native turns, call `admit_native_memory_retention` with the exact Archive conversation, branch, and committed user node. For copied capture, use `NativeImportPlan::bind_memory_retention` with the binding and the verified completed user message ID. The copied snapshot and its normal predecessor and removal checks are still required. A new Episode ends at the user node and preserves the remaining turn range for ordinary processing.

Use `Instance::memory_retention_status` with the request ID and the source conversation when known. The current grant and source standing govern the reply. `saved` identifies the verified owner, Memory ID, and revision. Other outcomes are `queued`, `held`, `unresolved`, and `unavailable`. Repeating the same request binding returns the existing outcome. An explicit request and its status lookup award no retrieval Freshness.

Explicit Memory requests preserve the current header version. Readers that predate the explicit request records can reject an owner containing those records. Update the compatible host builds before enabling the tool for a shared owner. [Implementation spec](planning/create-memory-tool-spec-2026-11-29.md)

## Native and copied-source import contracts

A ProcessingReport can finish in Held with a separate blocked diagnostic when a nonretryable provider rejection occurs. Its retry field remains absent. The diagnostic can contain a typed stage, route, settled counts, status and sanitized category/correlation metadata, without request or response text. Explicitly resume a held scope only after provider or configuration review.


`NativeImportPlan::from_path` prepares a bounded ChatGPT export or normalized manifest, optionally selected by a half-open RFC3339 window. `NativeImportPlan::from_hermes_copy` accepts a trusted host's already privacy-filtered text snapshot, including original profile/session scope, optional known branch/revision, ordered source message IDs, roles, timestamps, text, and provenance-only author metadata. Copy bytes and message sizes are bounded. The resulting receipt preserves the source digest and identity; a local Archive branch describes only the accepted copied view. Unknown source branch or parent identity is not asserted, and author metadata grants no PHY access.

`Instance::close_native_import_archive_stage(owner, import_id)` requires the
operating grant and a fully committed native ChatGPT/normalized file receipt
before semantic processing begins. It closes only Archive ingestion and
keeps the original receipt, Episode queue and ID. The operator can stage
another source into the same owner; `native_import_statuses` lists retained
states, including `ArchiveClosed`, with the durable original activity cut.
Only the earliest deferred source can resume as the active semantic epoch;
close any later currently staged source first. Resuming via normal native
processing takes the current semantic Memory/Graph/vector cut without
changing the original Archive source identity. Native historical Freshness
settles deferred batches at their own accepted source activity cuts rather
than moving older Memory admission to later staged turns. No ordinary live
mutation or verified-copy rewrite is permitted while an import remains
deferred. Copied host imports and partially semantically processed imports
are not supported by this archive-only close operation.

A ChatGPT JSON file plan additionally discovers exported `thoughts` and
`reasoning_recap` records and recognized nonnegative numeric usage counters
in `metadata.usage` or `metadata.token_usage`. Echo uses the accepted
Archive node itself, the first unambiguous retained descendant, or the nearest
retained ancestor at a branch fork. It preserves source message ID, sequence,
and original timestamp; it does not invent unknown call IDs or import raw
analysis text. Missing timestamps, unattachable sources, unsupported records,
and records outside the time window are counted separately. The coverage's
`echo` object distinguishes observed records and attachable events from
conversations without source evidence. The staging receipt counts new and
already-present Archive turns and Echo events separately. Identical source
replay after a partial staging recovers missing records under the original
import ID without duplicating already accepted evidence. A byte-identical
legacy ChatGPT source with a committed text-only receipt may recover a missing
Echo suffix only after verifying its existing exact receipt, source turns and
Episodes; conflicting Echo is an error. Echo does not enter Archive text,
episode extraction, embeddings or provider requests.

Insomnia can process an imported Episode containing one accepted turn up to the native import turn limit of 256 KiB. Supplemental Archive evidence and multi-turn Episodes use the 128 KiB text limit. Native import processing checks the complete Episode before claiming work and reuses accepted Episode identities on resume.

`Instance::start_import_entity_resolution` uses the native import ID and the same owner grants, destination checks, and Insomnia checkpoints as full processing. It drains Insomnia within the Episode cap, extracts exact mention spans from accepted Memory bodies, settles Dream, and resolves those spans in their owning REL or PHY. It also accepts an exact held Episode ID for retry. The report marks `ImportStage::Entity` complete at the cutoff. An open import retains `ProcessingState::Incomplete` and remains staged for later settlement. An already completed import can fill missing extraction and resolution work on its existing Dream graph and reports `Ready`.

Live and native processing report `ProcessingState::Deferred` when a retryable dependency leaves work unfinished. The optional `retry` diagnostic provides the safe reason and can include a delay. Insomnia reports the durable `retrying` count and earliest `next_retry_ms` when present. Calling the same processing target after the delay resumes accepted work through its existing checkpoints.

Dream maintenance runs through the configured owner runtime and the ordinary live Dream processing stage. The hosted runtime binding enrolls authenticated writable owners. The timed worker and explicit live drain share the same owner-local cooldown and processing lease. [Maintenance behavior](architecture/semantic-processing.md#dream-maintenance)

For live automatic processing, the trusted source adapter calls `NativeImportPlan::bind_hermes_live_source` with the PHY recorded at session admission and the original UID of a user message it verified, if available. Staging requires independent operating grants for both the source REL and that PHY. Raw copied author labels remain provenance. Gateway records an authenticated Archive principal only for the exact attested user row, after checking the non-bot author ID against the Instance principal.

Process a bound copied import with its original destination in `ProcessOptions`. The Archive receipt seals that destination before extraction. A missing or different destination fails admission. Insomnia holds a personal proposal without a verified source user and exposes `personal_attribution_held` in authorized processing status. Before the import completes, the same owner-local Dream workflow used by live processing settles the accepted PHY Memories for ordinary recall. Existing copied imports without this binding remain unbound. Native file imports retain their existing destination selection and processing stages.

A trusted host can use `from_hermes_copy_with_echo` or `from_hermes_copy_extension_with_echo` to add model-round markers, provider summaries, and tool calls and outcomes with redacted model-visible text. Archive retains user, commentary, and final messages in copied-source order. Each Echo event has a stable sequence within its source message, and each result links to a preceding call on the same source and round. The host redacts private data before creating the copy. Core caps the copy at 128 messages, 1,024 Echo events, 16 KiB per Echo text field, and 256 KiB of serialized source and evidence. An empty Echo projection preserves the original copy identity.

`Instance::read_hermes_copy_source` reads an inclusive message range from the authenticated principal's exact accepted copy receipt. `Instance::read_hermes_archive_range` checks the supplied Archive generation version and walks an inclusive native ancestry range across receipt segments. Both require REL read access and return ordered source coordinates, Archive text, and redacted Echo. A missing body, tombstone, unavailable receipt, or invalid range makes the exact projection unavailable.

After a native import epoch completes, an operator can call `Instance::publish_archive_vectors` with a configured embedding route to activate a searchable generation. The gateway verifies the embedding compatibility profile, embeds missing Archive fragments in bounded calls, and checks the captured Archive cut again at publication. The refreshed generation excludes tombstoned conversations. The returned `ArchiveVectorPublication` identifies the active profile, generation, source cut and vector version. `Instance::current_archive_vector_generations` is a read-only check for active generations at the REL's current Archive cut. It uses the REL view grant and needs no inference route.

For incremental copied-source import, `from_hermes_copy_extension(snapshot, predecessor_sha256)` accepts only a new contiguous suffix. Publication checks the authenticated predecessor receipt and exact current branch head under the owner writer boundary. The extension identity binds both the prior digest and suffix; changed prefixes, branch/head changes, duplicate IDs, or stale anchors are refused. Exact retry does not allocate duplicate Archive turns. An extension after rewind uses the resulting head digest from the removal receipt. Message IDs retired by a rewind stay reserved.

Use `Instance::apply_hermes_copy_source_change(owner, scope, source_sha256, event_id, change)` for a committed host transcript change. `Delete` accepts a receipt identifying the authenticated conversation and tombstones all of its accepted extensions. `Rewind` requires the exact active head and the last surviving copied message UID, with an empty prefix represented by `None`. The receipt binds the event to the owner Archive cut and returns the resulting head for rewind. Exact retries return the recorded receipt. Settle an open import epoch before applying a new removal. `tombstone_hermes_copy` remains available for whole-source deletion. Archive and restore are host metadata changes and require no source removal.

`read_hermes_copy_active_message_uids` pages the current head's stable UIDs newest first, up to 128 per page, for a host to intersect with its committed transcript-removal receipt. Copied Archive and Echo reads enforce the current removal cut, including when a caller supplies an earlier receipt. Derived Memory and Observation bodies with removed provenance are unavailable through inspection, search, and retained delivery. Independent evidence remains eligible. [Cascade contract](planning/copied-source-deletion-cascade-spec-2026-11-24.md)

With an open native import and an accepted source receipt, the REL operator can call
`Instance::publish_native_import_archive_vectors(owner, import_id, endpoint)` or `Instance::publish_configured_native_import_archive_vectors(owner, import_id, runtime)` to publish Archive vectors for the current accepted REL cut.
The specified embedding endpoint must support bounded requests. Archive document requests carry up to four passages at a time. The `NativeImportArchiveVectorPublication` receipt records the compatibility profile,
generation ID, source Archive version, and searchable fragment count. Eight-turn windows use two-turn overlap. Windows above 12,000 UTF-8 bytes, including role labels, are split into separately embedded passages. The splitter keeps complete turns together where they fit and cuts within an oversized individual turn at a UTF-8 boundary, favoring nearby whitespace. Archive embedding documents and configured Archive query embeddings use locally redacted text. Supported PII and credential patterns are replaced with typed placeholders before inference. Name and address matching depends on recognizable context or formatting. Archive citations and lexical search use the original source text. This call leaves the import available for later
semantic processing and does not bind its semantic processing plan.

### Hosted source processing controls

A running host uses `SourceProcessingControls` for one profile and principal. It serializes `status`, `command` and `permits_dispatch` with its existing source-processing scheduler. The host passes its own mounted operator Instance and verifies the current source journal and withdrawal fence before retrying. Hosts that track Archive vector follow-up separately pass its busy state through `command_with_follow_up`. Core checks `OperateRel` and independently checks `OperatePhylactery` when the open import has a recorded private destination.

The optional status section includes admission disposition, the control revision, open import work counts and up to 32 exact held Episode targets. An action carries a bounded request ID and the expected control revision. Retry also carries the target's import ID, Episode ID and work revision. An accepted Pause persists the gate and signals the owned job. A Resume opens admission. A checked Retry commits the existing held-work transition under the owner writer. A lost reply replays the recorded result for the same command. Reopening finishes a pending retry intent before allowing dispatch. [Operator workflow](operator-workflow.md#hosted-source-processing-controls) · [Control types](../src/processing_control.rs)

### Conversation moves

Call `Instance::move_hermes_copy(source, destination, &scope, head, move_id)` for a staged or settled copied chat. Both RELs must be mounted for writing with `OperateRel` grants. Keep the original profile, conversation identity and exact current head. Persist a unique move ID and the requested route before calling. For governed access, `GovernedRelOperation::MoveSource` checks export and withdrawal on the source and capture and import on the destination.

Stage committed turns and reconcile pending rewinds first. An open source import must match this copied chat and head exactly. An unrelated open import or a busy destination blocks the move. Project-backed external attachments cannot be copied as owned payloads.

The move works offline. Check the receipt’s `source_work` and `destination_work` after activation. Resume live processing on each indicated owner with `import_id: None`. Use `work_phy` only for destination work under the original authorization. Governed hosts use `GovernedRelOperation::ResumeMove` with the matching chat and move ID. Save the receipt until processing acknowledges the work. The old import ID is retired at departure.

A completed Dream settlement travels with its Memory. Unfinished extraction retains its explicit save request ID and can resume from a matching checkpoint. When only part of a Memory’s evidence travels, both owners withhold the composite and queue extraction from their own surviving passages. Perception reviews affected claims in their original REL.

On success use `ConversationMoveReceipt.resulting_head` for the next extension, rewind or delete. Preserve the original capture receipts. An interrupted operation retries with the same arguments. A changed request needs a new ID. Route only against the pending host intent. A previously returned receipt describes history and cannot switch the current route. Moving back is a new move from today's owner with today's head. It preserves intervening rewinds and cannot undo deletion.

Upgrade all clients before a move. A first move may upgrade either or both 2.1 RELs in place at their mount names. Keep room for a second physical copy of each 2.1 file. Older readers reject 2.2 with `UnsupportedVersion`. Keep the [offline original and migration files](architecture/storage.md#rel-22-conversation-moves) together until recovery is complete. Never reopen a backup as a second active owner.

## Bounded inspection and Community projections

`WorkspaceManagement::inspect(query, cursor, limit)` returns an `InspectionPage` with an exact `InspectionCut`, items, an optional continuation, and `truncated`. The `InspectionCursor` is opaque and bound to the file, query, and exact cut; reusing it after owner changes or with a different query fails stale. Pages are limited to 128 items and 256 KiB. Callers must continue with the returned cursor and cut rather than inventing offsets for cursor-based queries.

- `InspectionQuery::MemorySummaries(filters)` filters by text, category, memory type, lifecycle, and current Community. Query text is limited to 4,096 bytes, category/type filters to 128 bytes, titles to 256 bytes, excerpts to 512 bytes, and the scan window to 512 Memory IDs per page. It returns cut-bound continuation; terminal Memory entries do not expose their title or body. A page reports truncation when the supported scan window is reached.
- `Instance::inspect_memory_summary(owner, kind, cut, id)` reads the selected Memory's current summary by ID. It uses the same lifecycle, canonical status, and Community projection as the paginated list and requires the owner read grant and exact inspection cut.
- `InspectionQuery::MemoryGraph(query)` returns a bounded Memory-to-Memory neighborhood. Requests allow 0–128 distinct seed IDs (zero scans at most 512 initial candidates), depth 1–3, at most 500 nodes and 1,000 edges, and may bind an expected cut/community. The walk examines at most 4,096 relations and is also bounded by serialized page bytes; the result marks truncation rather than implying the graph is exhaustive.
- Exact detail, history, provenance, Archive turns, graph neighbors/edges, entities, relationships, Communities, and Community members use their corresponding `InspectionQuery` variants. Community membership reads require the accepted current Community generation and return bounded pages.

Current Memory detail includes `freshness` for admitted, unarchived REL Memories, scored through the accepted activity at read time. Archived Memories retain their lifecycle and graph evidence and have no active Freshness score in this view. A score of `-100` is a valid Dormant score for an admitted, unarchived Memory. Exact historical revision inspection omits the current score.

`rename_community_at_cut(expected_cut, request)` accepts the stable principal-scoped request ID, Community ID, expected Community generation, and validated name. The `CommunityRenameResult` returns Community metadata (including generation, graph version, member count, name origin/current status), resulting cut, `changed`, and `replayed`. A changed name advances Community metadata generation while preserving Graph version and membership; it does not run Dream or generate a new partition. Exact replay returns the original accepted effect. Pruning and storage reclamation preserve the durable user-name receipt.

`WorkspaceManagement::preview_community_recompute()` calculates a fixed-seed Leiden partition for the active graph Memories using REL read access. `apply_community_recompute()` requires `ManageRel` and a writable mount. It captures fresh input, then checks the same owner and Memory, Graph, and Community versions before publication. Stale input returns `ProductErrorKind::Stale`. A successful apply returns the durable generation and whether it was newly written. An identical current partition reuses its generation. Both methods return coverage, the Community size histogram, modularity, and a digest over the sorted member groups.

## Same-REL Observations

Perception discovers ordinary and relational claims in one authorized, writable REL. A managed session with General, Embedding and a configured decision endpoint runs the workflow. Initial discovery is bounded. Recurring discovery runs every 25 newly settled source Memories and rotates up to 15 Stale and five Dormant samples. Settled evidence and sampled passages can reach existing claims through their receptors between discovery runs. [Runtime configuration](configured-runtime.md) · [Perception workflow](planning/perception-implementation-plan-2026-11-24.md)

Use `WorkspaceManagement::list_observations`, `inspect_observation`, `observation_history`, and `inspect_observation_evidence` with the owner REL's read grant. Page continuations bind exact owner state. A pending claim shows its last verified wording and status in inspection. Current Observations join Memories in one lexical, hybrid, or semantic search and share its candidate and result limits. Agentic query and refinement use the same candidate selection for both. Each Observation keeps its stable identity, revision and exact evidence. Mentioned-time searches use the verified Observation validity window. Graph traversal accepts Memory seeds. New delivery and new derivation require current standing. Previously accepted manifests can recover the exact retained revision.

`Instance::deliver_retrieval_confirmed` confirms the exact prepared selection through the trusted host. `RetrievalDeliveryOutcome::Confirmed { recorded_memory_use }` reports a newly completed delivery. The flag is false for an Observation-only selection, which earns no Memory Freshness credit. `RetrievalDeliveryOutcome::Replay` reports an exact operation that already completed. The existing `deliver_retrieval` method returns whether it added a durable Memory-use receipt.

For an authorized PHY, use the same Observation inspection operations directly on `Instance` with the PHY owner and `OwnerKind::Phylactery`. The paged heads, retained revision history, and exact evidence reads use that owner's local proof. Ordinary recall withholds pending or withdrawn claims. [Active-PHY Perception](planning/phy-perception-spec-2026-11-27.md)

A dedicated managed-stage host can call `Gateway::set_perception_only_runtime` to bind Perception without starting Dream maintenance or Identity. `Instance::validate_managed_stage_policy` checks the selected stage against both explicit owner grants and configured owner policies. `Instance::managed_audit_status` requires read access to the REL and PHY and returns durable `ManagedAuditStatus` audit and Ego metadata, including `PerceptionProgressStatus`. Exact-current Ego and schedule quiescence are separate: below-cadence changes can leave a valid previously covered summary without a refresh currently due.

Observation claims and manual Relationships have distinct identities and histories. A relational Observation publishes through the same native Perception writer as an ordinary Observation. Existing 2.1 owners can open with an empty Observation history. Owner files with Observation publications require a reader that supports the new carrier. [Owner replay and maintenance](architecture/owner-session.md)

## Cross-REL Entity identity

During a normal authenticated session Core looks for pairs of active, non-principal Entities in distinct mounted RELs. One session must be allowed to manage a writable REL and read the peer. A whole name or alias can match across files after lowercasing and normalizing whitespace. Two differently named Entities can also qualify when the Memories mentioning each contain the same structured identifier, such as a hull number or software package ID. A signal occurring on more than 32 Entities in either REL cannot nominate a pair on its own. Discovery runs without inference. The resulting pair enters the same evidence comparison as a manually selected pair.

`list_entity_identity_pairs(peer_owner, after, limit)` on the recording REL lists recorded pairs for that peer, including unresolved pairs. Use `None` for the first page and the last pair's `(local_entity, peer_entity)` for the next. Page sizes are 1 through 128. Pass the returned IDs to `inspect_entity_identity` to read the decision and citations. If either REL is eligible to record an automatic comparison, Core prefers the lower owner ID and skips pairs already recorded in either direction.

`compare_entity_identity(local, peer_owner, peer)` compares one explicit pair and records the receipt in the `WorkspaceManagement` owner REL. It requires `ManageRel` on that REL and read access to the peer, which may be mounted read-only. Entity IDs are owner-qualified, so equal ID bytes across RELs remain distinct endpoints. Core follows each Entity's resolved mentions into its current, directly sourced Memories. This includes migrated resolutions that retain an exact mention position and Entity ID. It also considers grounded Relationships when present. A shared name alone leaves the pair unresolved without a model call. When both sides have independent context, Core makes one call to the configured Entity endpoint. Independently worded accounts can identify the same Entity. Each cited excerpt must match its own source. Repeating a comparison with the same evidence, policy and bound route returns its existing receipt. `SameIdentity`, `RelatedDistinct` and `Unresolved` are revisable automatic judgments for any Entity kind. `RelatedDistinct` means the cited evidence distinguishes the two referents.

`inspect_entity_identity(local, peer_owner, peer, revision)` requires read access to both RELs. It returns `None` before the pair has a receipt, otherwise the selected receipt with `Current`, `Pending`, `Historical`, or `Unavailable` state and cited quotes when both RELs still retain the verified spans. A superseded receipt can still show its original quotes after a correction. Match each `IdentityCitation` as `Mention { side, mention }` or `Relationship { side, relationship, memory }`. Positions index the corresponding evidence on that side of the receipt. `cited_quotes` follows the citation order. Earlier Relationship-only receipts remain readable.

Core revisits previously recorded pairs during an authenticated session with `ManageRel` on the recording REL and read access to the peer. Opening a new session with those grants picks up changes made while the workspace was closed. The Gateway uses its configured Entity endpoint for judgments that need inference. If the endpoint is unavailable, a change that requires it stays pending. Core can record insufficient evidence locally. Only the recording REL receives a receipt. Each Entity keeps its original ID and graph edges.

### Confirm or undo separation

A trusted host calls `TrustedHostAdmission::install_with_entity_review` at setup with the nonsecret principal IDs it designates as operators. Keep the returned `EntityReviewAuthority` in the user interaction handler. Bind it to the operator's authenticated Instance. Both actions require management access to the recording REL and independent read access to the peer. Hermes currently exposes automatic comparison only.

1. To confirm separation, start from a current comparison receipt. Call `EntityReviewSession::prepare(pair, Confirm)` and show the owner-qualified pair, the recording REL, the evaluator judgment and any disagreement. For undo, pass `Undo { target_revision }` and show the exact confirmation and its operator. Retain the prepared action and its `preview().action_id` on the server.
2. On deliberate approval in that session, call `commit(&prepared)`. An uncommitted preview expires after five minutes. Reopen the review after a relevant change, remount or expiry. Retrying a committed action in the same session returns its original event, even after expiry. After reconnecting, the same operator can use `recover(pair, action_id)` with the required grants.
3. Read `inspect_entity_identity` for the selected evaluator receipt and its freshness. The `effective` field always gives the pair's current answer, even when inspecting an earlier receipt. An applicable confirmation gives `ConfirmedSeparate`. After undo, the answer comes from the current evaluator receipt, is pending reconsideration if its evidence or route is stale, or is unavailable if an endpoint is unavailable. Use `inspect_entity_separation` with a revision to inspect earlier operators and decisions. Both reads require access to both owners.

Later edits to the reviewed Entities preserve the confirmation when both histories retain the reviewed revisions. A replacement with an unverifiable history requires a fresh operator review. Only the latest separation event can be withdrawn, and it must be a confirmation. A designated operator may withdraw it even if another operator made it, an endpoint has retired, or continuity can no longer be verified. Undo appends to the recording REL and leaves every superseded confirmation historical. [Confirmation and undo contract](planning/cross-rel-entity-separation-confirmation-spec-2026-11-23.md)

## REL dependencies

`WorkspaceManagement::rel_dependencies()` reads the local direct declaration and its generation. `replace_rel_dependencies(expected_generation, dependency_ids)` replaces it with `ManageRel` and a writable source. Direct targets must be mounted RELs the caller can read. The proposed reachable graph must resolve and be acyclic. An unchanged declaration reuses its generation. An empty replacement clears it. Existing files open at generation zero with no dependencies.

`resolve_rel_dependencies()` returns the ordered, granted closure, ending with the source REL. A denied branch contributes no owners through that path. A granted dependency that is unavailable prevents a partial resolution. `Instance::prepare_context_workflow` renders current stored Ego syntheses from the resolved dependencies ahead of the primary request as budgeted evidence. Caller token estimates cover the base request. Requests, plans and finalization recheck the resolved mounts, declarations and synthesis cuts. Compaction uses its original transcript sources.

`Instance::scoped_rel_dependencies` takes a trusted host's selection. `RelDependencyScope::PrimaryOnly` restricts the graph to the primary REL. `Project(owner)` follows one declared direct dependency and its granted descendants. `All` follows the conventional granted closure. `begin_memory_context_turn_with_dependencies` allows bounded read-only searches and exact follow-ups over the selected dependencies. `begin_scoped_retrieval_with_dependencies` and `begin_scoped_chat_retrieval_with_dependencies` include the selected branch in the ordinary ranking with the primary REL and active PHY. Each result retains its source owner and exact revision. Recovery rechecks the mounted scope and selected evidence. Confirmed use can credit eligible memories in the primary REL.

## Ego

The authorized native host can reset the exhausted verification budget for the selected ready REL Ego run using Instance::retry_held_rel_ego_verification after stopping its existing worker. Supply the same protected profile, mounted PHY and configured route. This does not discard accepted stage receipts or other owner work.

`Instance::start_ego_worker` binds the explicitly selected writable PHY, readable source RELs, configured routes and a profile-local pending directory. The host retains the worker handle while that admission is current and drains it before changing the profile's routes or mounts. Ordinary chat read credentials can call `ego_context` at request assembly with active owner IDs, query and host token budget.

Persistent-agent hosts call `ego_context_with_options` with `EgoIdentityPolicy::Exclude` and the selected `RelDependencyScope`. The package leaves Identity empty and never passes its text to the counter. Pins, the PHY summary and the scoped REL summaries use the available budget. The host retains its own system instructions and personality. Stored Identities remain available to authorized ordinary assistants and management callers.

`ego_pins` gives the Inspector and assistant the same scoped lookup. `pin_anchor`, `modify_anchor` and `delete_anchor` require the owning write grant and an exact Pin revision for edits and removal. Priority-only patches preserve the text. Named PHY Identities have separate revision and selection controls. The trusted host presents the immutable `prepare_ego_identity` draft and uses `approve_ego_identity` after user approval. The approval is bound to the owner, mounted writer, originating Instance and exact revision.

Authorized summary inspection returns current or retained revisions with exact source coordinates. REL summary edits append changes on the same topic or point ID and require an expected summary and item revision. The package ranks and packs from current authorized evidence without changing source Freshness. [Ego design](planning/ego-implementation-spec-2026-11-27.md) · [Product controls test](../tests/ego_controls.rs)

The explicit import Ego worker can publish a fresh PHY cut after a single distinct Memory change. Compatible Perception still completes any already-tracked shared run; idle shared eligibility does not prevent the explicit worker from progressing independently below routine cadence. Routine Ego keeps its five-change threshold.

## Maintenance and reconciliation boundaries

Rewrite, prune, repair, reclaim, copy, and reconciliation operations create a new destination and never replace an existing source or destination. Quiesce writable owners before preparing copy maintenance, and independently reopen/verify the result. Fresh-history rewrite fails closed when authenticated user Memory correction, retirement, association, or Community naming authority/request history cannot be preserved.

Public REL reconciliation requires both inputs to have the same owner identity. Identical and strict-prefix histories use a verified exact-copy path; supported divergent REL histories use semantic replay into a distinct destination and report replay counts. Divergent tails containing unsupported authenticated user-operation evidence are rejected rather than silently dropped. The internal Application verified-copy helpers also support same-owner REL/PHY prefix copies. There is no public Root/CLI PHY reconciliation API, cross-owner reconciliation, arbitrary semantic merge, or in-place rewrite.

The public facade is a hard cut from the old `Cva` name; there is no compatibility alias. Normal runtime opens REL 2.1, REL 2.2 and PHY 2.1 files and has no 2.0/FRS07 reader or converter. Arbitrary Dream/Insomnia maintenance, a deployed network daemon, unrestricted provider administration, and public mutable store/Container access are outside this API.

## Errors and compatibility

Fallible product methods return `ProductError` or a more specific configuration error. `ProductErrorKind` distinguishes input, authorization, revocation, conflict/stale state, wrong format, unavailable service, verification, I/O and unsupported operations. Callers should branch on the kind when recovery differs and avoid parsing error text as a stable machine protocol.

The serialized `ProductErrorKind` values are `wrong_format`, `admission`, `unauthorized`, `revoked`, `unavailable`, `unsupported`, `stale`, `conflict`, `writer_unavailable`, `publication_collision`, `io`, `verification`, and `invalid_input` (defined in [`src/error.rs`](../src/error.rs)), mapped exhaustively from Gateway, queue, and management errors. `ProtectedRelInfo.governing_profile_id` is `Option<String>` (`None` for passphrase-protected RELs, omitted in JSON), and `Rel::open_protected` / `Gateway::open_quiesced_rel` support quiesced verification, reconciliation, and inspection of passphrase-protected RELs. Refresh current cut/revision evidence after stale/conflict failures; inspect the existing writer after writer-unavailable; choose a new destination after publication collision. Authorization, format and verification failures require correcting the underlying authority/input or preserving the file for investigation, rather than blind publication retries.

Runtime accepts REL 2.1, REL 2.2 and PHY 2.1. It does not read the retired 2.0/FRS07 format or convert it. Public APIs intentionally use `Rel`, not the historical `Cva` facade. Copy maintenance creates a new verified destination and fails if that destination already exists.

A covered runtime failure exposes `ProductError::diagnostic()`. Its safe projection carries `code`, `summary`, `operation_ref`, `action` and optional provider status or retry delay. `safe_diagnostic()` also supplies a coarse projection for errors without a specific cause. A host can bind one reference to its synchronous call and reuse the returned detail at the error boundary. Use `kind()` for the existing recovery contract. An operation reference is an opaque log correlation value.

The diagnostic codes distinguish `route_unconfigured`, `provider_rejected`, `inference_transport`, `inference_backpressure`, `inference_invalid_response`, `stale_cut` and `delivery_unconfirmed`. Actions are `none`, `wait`, `refresh` and `reconcile`. An action describes known recovery conditions. The existing worker owns scheduling and publication. [Diagnostic types](../crates/reliquary-runtime-gateway/src/diagnostics.rs) · [Operator workflow](operator-workflow.md#read-runtime-diagnostics)

## Live work

`Instance::live_status(owner, kind)` returns a version 1 snapshot for an already-mounted owner. It requires `OperateRel` or `OperatePhylactery` for that owner. `workflows` lists admitted producers, and `items` carries up to 32 status rows. Rows can report a stage, a wait, an attempt reference, committed progress and a structured diagnostic. During a retry, `retry_in_ms` comes from the worker's scheduled deadline. Status reads use cached runtime state. A fresh mount starts with an empty live view, and the normal progress and receipt APIs supply retained history. [Live status types](../crates/reliquary-runtime-gateway/src/live_status.rs)

Managed Perception, shared audit, Ego, native import staging and owner processing report from their existing execution boundaries. `OwnerProcessingJob::live_status()` scopes the snapshot to that job's REL. Counts follow the owner and stage that supplied the record. Processing rows identify their work unit (episodes, memories, mentions, Memory vector mappings or publication receipts). Entity extraction counts accepted routing metadata per Memory, and resolution counts committed mentions, independent of parallel provider calls. A missing routing metadata input makes the mention denominator unknown. Import vector coverage counts accepted active Memory mappings for the bound profile; additional archive-vector publication has an unknown total rather than a misleading percentage. Already present mappings count on resume. `OwnerProcessingJob::live_destination_status()` separately reports its explicitly admitted PHY, with both owner grants checked. For a native Dream pass the owner-local row carries durable first-pass source counts: eligible, settled, remaining and excluded, plus the current fixed capture pair total, resolved and pending when available. Pair resolutions never inflate committed Memory settlements. Resume reconstructs counts from the ledger. `Instance::native_import_dream_progress(owner, import_id, destination)` is the corresponding read-only named-epoch projection; absent/unknown counts are null. The optional duration fields are milliseconds, and `observed_at_ms` and `last_progress_at_ms` are Unix timestamps in milliseconds.

`ChatRetrieval::live_status_reader()` and `MemoryContextTurn::live_status_reader()` return a `RetrievalLiveStatus` for the exact controller. Its `snapshot()` rechecks the existing retrieval binding, and the reader expires when the controller drops. Foreground work is visible through that reader. The existing confirmation path determines delivery and awards Freshness. [Chat retrieval](../src/retrieval/chat.rs) · [Memory Context](../src/retrieval/memory_context.rs)

A deferred Insomnia report may expose provider_retry_ms for the selected provider pause. It is distinct from retry.retry_after_ms (the original provider hint, if supplied) and insomnia.next_retry_ms (the earliest queued Episode retry); the terminal live countdown follows the selected provider pause deadline.

## Protecting evidence

Relevant executable contracts include `tests/public_api.rs` (owner identity, kind isolation, grants, revocation, copy reopen and history); `tests/native_import.rs` (authenticated import replay after reopen); `tests/oc06_inspection.rs` (`hp02_memory_summaries_filter_and_page_without_returning_bodies`, `hp02_memory_graph_expands_active_neighbors_at_one_cut`, and other bounded/cut-bound projections); and `tests/oc06_routed_provenance.rs` (grant requirements and terminal source). The separate Root-only consumer tests cover checked create replay in `tests/external-consumer/tests/checked_memory_creation.rs`, correction/retirement in `tests/external-consumer/tests/user_memory_correction.rs`, link/unlink replay in `tests/external-consumer/tests/memory_association.rs`, and Hermes extension/terminal scope in `tests/external-consumer/tests/operational_processing/hermes_copy.rs`. `tests/community_management.rs` protects cut-bound naming and replay. `tests/entity_identity.rs::{identity_namesakes_revisit_correction_restart_and_grants,identity_paused_evaluation_rechecks_peer_and_revocation,identity_readonly_peer_and_equivalent_concurrent_requests_publish_once}` covers pair receipts, freshness, grants, race rejection, read-only peers, and equivalent concurrent calls. The [operator review tests](../tests/entity_identity/separation.rs) exercise confirmation against a conflicting evaluator judgment, authorized undo after a replacement, and restoration of the effective answer. CLI parity and operational behavior are covered in `cli/tests/cli.rs`, `cli/src/operational_tests.rs`, and `cli/tests/g4_corpus.rs`.

## Governed owners

A trusted launcher opens a `GovernedService` with the profile catalog and service-account directory. `GovernedDaemon` serves the local control endpoint. `GovernedClient` uses the configured profile for hosted handoff or companion OAuth sign-in. A session binds the registered PHY. Each profile service admits up to 4,096 unexpired sessions and accepts IPC frames up to 1 MiB. At session capacity a new admission returns `unavailable`. Previously admitted clients retain their current access. `GovernedRelTarget` names both the scope and owner for a typed `GovernedRelOperation`.

Direct inspection, Memory and Pin edits, ranked recall, and copied-source operations use the current exact grant. Ranked recall uses the active PHY and authorized parents in the active REL's topology. Ordinary retrieval preview has no delivery credit. A host submits a turn's copied source through verified hosted admission. The saved host binding preserves source namespace and receipts when the REL was converted. [Profile governance](architecture/governance.md)

`GovernedRelOperation::ResumeCapture` accepts the exact accepted native import ID and optional original host source identity. It requires Admit Work and uses the receipt's registered PHY when the work is routed. Capture acknowledgement means the source was durably staged. The service owns subsequent processing and recovers open canonical receipts on startup. [Copied-source processing](architecture/governance.md#copied-source-processing)

`GovernedRelOperation::WorkControls` returns the durable revision, pause state and exact retry targets under View Work. `ControlWork` applies a `SourceProcessingRequest` under Pause Work, Resume Work or Retry Work as appropriate. It uses the same request IDs and expected revisions as hosted processing controls. Supply the original attested source identity for a legacy copied receipt. Resume may be retried after an active worker yields. [Copied-source processing](architecture/governance.md#copied-source-processing)

`GovernedRelOperation::PruneMemory` accepts up to 128 exact terminal Memory IDs and requires Prune Memory for that REL. The receipt identifies a verified encrypted maintenance artifact by its service-generated ID and includes the prune manifest digest. The active REL and its mount stay in use.

`GovernedRelOperation::Copy` requires Copy Owner and returns the service artifact ID and logical proof of an authenticated encrypted snapshot. The service supplies the destination in its private artifact directory.

Hosted chat uses `GovernedClient::begin_memory_context` and the typed Context operations on a service-issued turn. The service applies the registered PHY, scoped sources, and exact follow-up access. Freshness can be awarded when the trusted host confirms consumption of the exact prepared operation. [Profile governance](architecture/governance.md)

## Runtime policy API

Fresh standard runtime configurations use GPT-6 Luna for General and Dream, GPT-6.2 Sol for Insomnia and Entity extraction/resolution, and Jev 1.16 for the dedicated Entity resolution decision endpoint. Existing saved model selections (including absent optional routes) remain authoritative: loading a configuration does not migrate or silently substitute an unavailable model. Provider readiness remains an explicit operation, and embedding profile identity is independent of this default refresh. See [configured routes](configured-runtime.md).

Use [RuntimePolicy](../src/configuration/policy.rs) with `RuntimePolicy::parse`, `catalog`, `effective` and `digest`. `ReliquaryConfig::inspect` reads a profile without migrating credentials. `preview_policy`, `apply_policy`, `policy_at`, `policy_history` and `rollback_policy` cover the revision lifecycle. Apply and rollback save immediately. `InferenceContract::fork` pins the operation base. `preview` and `verifier_preview` accept synthetic replies.

`configured_runtime()` binds the saved policy. Hosted callers can use `ConfiguredRuntime::with_policy` after installing their endpoints, then clone the result across owners. Use `with_host_policy` on an unbound runtime to enforce trusted `HostRestrictions`. Disabled systems and numerical ceilings survive owner overrides and policy replacement. Inspect `effective_policy` on the bound runtime for the resulting values. `inference_status` reports admissions and peak usage for a bound policy. A host can take a `for_manual_run` view for an authorized operation and discard it immediately afterwards. The view retains the original counters. `replace_policy` validates a replacement before invalidating previous dispatchers. Existing calls retain their permits until return and a response crossing the change is rejected. Do not install a manual view as an unattended runtime. See [settings and limitations](configured-runtime.md#execution-controls).

Entity processing policy bounds independent Extraction batches and individual Resolution mention evaluations to 1–16 workers, with separate Decision and General admission limits under the shared ceilings. The default remains one worker. A local capacity-wait timeout is distinguished from provider rejection or backpressure; completed owner writes are not silently replayed.

Runtime policy exposes optional profile-wide and per-system outbound credential/PII redaction, with canonical provider inclusion/exclusion and category overrides. The selected endpoint, operation contract and effective policy are checked at dispatch; unsupported owner-specific redaction overrides are rejected. The controls do not modify accepted local source records.

## Related docs

- [Operator workflow](operator-workflow.md)
- [Configured runtime](configured-runtime.md)
- [CLI reference](reference/cli.md)
- [System architecture](architecture/system.md)
- [Owner-session architecture](architecture/owner-session.md)
- [Gateway architecture](architecture/gateway.md)

## Notes

The source of truth is Root's `src/lib.rs` export list and the flat modules `src/owner.rs`, `src/host.rs`, `src/host_admission.rs`, `src/host_context.rs`, `src/host_entity_review.rs`, `src/host_external_source.rs`, `src/host_instance.rs`, `src/host_project_source.rs`, `src/management.rs`, `src/processing.rs`, `src/retrieval.rs`, `src/native_import.rs`, `src/maintenance.rs`, `src/maintenance_owner.rs`, `src/maintenance_operations.rs`, and `src/configuration.rs`. Internal crate visibility is not public consumer support.

The explicitly scoped `Instance::managed_stage_availability` check distinguishes unavailable configuration and disabled owner policies before a managed continuation starts; it requires the same grants as a managed run and reports only fixed dispositions.

### Import lifecycle

ImportLifecycle records the caller-selected ImportLifecyclePlan in a private profile-local journal keyed by the authenticated principal, REL history, accepted import receipt, exact imported batch and destination PHY. Use run with the same authenticated Instance and a dedicated Gateway for managed work. The native stage, Perception and Ego remain separately selected and durably checkpointed; failures retain safe code and absolute retry eligibility. The journal does not authorize data access or replace owner receipts. The governed host uses its existing source controls and publication fence.

A lifecycle lease wait is a typed admission outcome, distinct from the bounded provider retry budget. Completed managed stage revisions and observation/settlement clocks are recorded and revalidated on reopen even after a later import advances the same owner. CLI processing receipts retain the native report.

The scoped `capture_managed_audit_receipt` and `verify_managed_audit_receipt` APIs bind the pair's completed Perception checkpoints to historical native transactions; their opaque receipts contain no audit evidence text.

`ImportLifecycle::run_background` continues one durable eligible tail pass separately from immutable foreground completion. `ImportLifecycleStatus.foreground` stores stage and owner dispositions; `background` exposes current tail status. The granted pair's original `native_import_foreground_receipt` exposes exact immutable owner-held exceptions, not a truncated log.
