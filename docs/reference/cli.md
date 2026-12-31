# Command line reference

Parent index: [Reference index](./INDEX.md)

## Purpose

This page records the current `reliquary` standalone CLI grammar, shared output contract, defaults and command-family behavior.

## Overview

Build with `cargo build --manifest-path cli/Cargo.toml --locked`. The program is a local host using the `reliquary-memory` Root API. It emits one JSON value on stdout for successful one-shot operations. Errors are JSON on stderr with `error.kind` and `error.message` and exit nonzero. Covered runtime failures add `error.diagnostic` with a safe code, operation reference and available recovery guidance. A returned result with `ok: false` also exits nonzero. `--json` is accepted as a global marker and removed before parsing; repeating it is an error.

No arguments, exactly `--help`/`-h`, and exactly `--version`/`-V` are special invocations. `--help` identifies the installed CLI package version and lists the supported commands. `--version` returns that same version in JSON. The CLI and its Root dependency share the Core release version, 0.3.2. The package check compares this version with the release tag, and the archive's `BUILD.txt` names the exact source revision. `--config FILE` may prefix a command and is rotated to the command arguments; commands that accept it may also take it in their own options. Default config path is `reliquary.cfg`.

`rel verify` and `phy verify` use ordinary 2.1 admission for files produced by the [offline history migration](../planning/owner-history-migration-plan-2026-11-18.md). The REL reader also supports 2.2. Verification preserves the existing format. Original FRS07 inputs produce a format error.

Use a CLI built against a Core revision with live copied-source binding support to verify RELs containing those receipts. Native file import retains its explicit destination options.

An owner can unlock a passphrase-protected REL directly. A managed encrypted REL uses the governing service named by its readable header. Governed commands can use the registered owner ID for any protection mode. [REL encryption](../architecture/storage.md#rel-encryption)

## Command families

| Family / syntax | Options and defaults | Contract and common diagnostics |
| --- | --- | --- |
| `setup [--config FILE]` | Interactive terminal prompts. `--config` selects an existing CVCFG for a plain workspace. | Opens or creates the chosen workspace, sets up routes when requested, and prints the MCP launch entry on stdout. |
| `mcp --rel PATH [--phy PATH] [--mount-rel PATH]… [--config FILE] [--read-only]` | Explicit selected owners. Omitted `--config` means no model runtime. Parent paths are admitted read-only. | Stdio tool server with scoped inspection and mutations. |
| `mcp --rel PATH_OR_ID --governance-config FILE --scope ID [--read-only]` | Service configuration and scope are required together. Use the owner ID for a registered plain REL. | Opens through the governing service and uses its registered PHY and model routes. |
| `rel create PATH [--passphrase [--stdin]]` | `--passphrase` creates an encrypted REL. | Creates a REL 2.2 with a fresh owner ID and `unspecified` header scope at a new path. The former `--scope` flag returns `invalid_input`. |
| `rel encrypt SOURCE DESTINATION [--stdin]` | Confirm an owner passphrase at the terminal or supply one line on stdin. | Publishes a verified encrypted copy to a new path. Both files carry the same owner ID and logical history. |
| `rel info PATH [--unlock [--stdin]]`, `rel verify PATH [--stdin]` | `info` reports locked metadata by default. Use `--unlock` to inspect a passphrase-protected REL. `verify` prompts for its passphrase. | Reads metadata or verifies the current REL. The scoped `info` reader can restore a verified checkpoint. |
| `rel repair-tail PATH [--stdin]` | Provide the owner passphrase. | Applies a lease-bound tail repair to a torn append on a passphrase-protected REL. |
| `phy create PATH`, `phy info PATH`, `phy verify PATH` | no flags | Create, open or verify a PHY 2.1 file. Exactly one path required. |
| `rel import PATH --source FILE --format chatgpt\|normalized [--start TIME --end TIME] [--phy FILE] [--dry-run] [--process] [--config FILE] [--profile-dir PRIVATE_DIR] [--managed\|--perception\|--ego]` | `--start` and `--end` must appear together. `--dry-run` and `--process` are mutually exclusive. `--config` requires `--process`. | ChatGPT raw exports may use half-open RFC3339 time selection. Normalized source selection is in its manifest. Dry run returns a plan, including supported ChatGPT Echo discovery; default stages conversation and Echo together under one ID and reports new/already-present counts separately; `--process` also runs configured processing. Echo stays local and is never part of Archive embeddings. Import diagnostics are stderr. |
| rel work lifecycle PATH --import ID [--phy FILE] [--config FILE] [--profile-dir PRIVATE_DIR] [--managed or --perception or --ego] [--resume-paused] [--lifecycle-status] | Reuse the same selected plan and exact PHY. The optional managed flags select both or individual managed phases. Use --wait-seconds to bound one managed invocation (1–86400 seconds). | Reopen the persisted profile-local lifecycle and continue from accepted stage receipts without the source file. Foreground completion may include durable isolated exceptions; actual hard provider blocks still stop the affected scope. The immutable foreground receipt distinguishes work completed, held, deferred, or not requested. |
| `rel work close PATH --import ID --stage archive` | Requires a committed native file Archive receipt before semantic processing. | Releases the ingest lock and retains pending work under the same ID. No inference, embeddings, or completion. |
| `rel process PATH --until idle\|ready\|entity-resolution [--config FILE] [--import ID] [--phy FILE] [--max-episodes N] [--live-status] [--wait]` | Config defaults to `reliquary.cfg`. The episode cap defaults to 128 and must be 1..=`MAX_PROCESS_EPISODES`. The target is required. `entity-resolution` requires an import ID. | Processes live work or a native import. The Entity Resolution target finishes Insomnia, extracts mention spans before Dream, and resolves them after Dream. |
| `rel work status PATH [--import ID]`, `resume PATH ...`, `stop PATH [--import ID]` | Resume accepts process flags plus `--episode` and `--saved-only`. Imported resume defaults to `ready`, otherwise `idle`. | Status is read-only. Imported work resumes with the configured model routes. The `ready` target verifies the accepted embedding profile when one is bound. `stop` currently returns Unsupported with “this local invocation has no control channel for another process; stop the owning process”. |
| `rel vectors status PATH --profile HEX`; `rel vectors build PATH [--config FILE] [--limit N]` | build limit defaults 128 | Status requires a 32-byte hex compatibility profile ID. Build invokes configured embedding route. |
| `rel insomnia\|dream\|entity-resolution\|freshness status PATH ...`; `<stage> run PATH ...` | status: `--import ID` for import status; Dream and entity-resolution may use `--phy FILE`; freshness supports `--limit N` default 32. Run accepts processing flags (`--import`, `--until`, `--max-episodes`, `--phy`, `--config`). | Insomnia status can show live or import processing. Dream/entity-resolution status show live stage progress. `run` without import is supported for Insomnia, Dream and entity-resolution; freshness has status only. |
| `rel perception\|ego\|managed status PATH --phy PHY`; `run PATH --phy PHY [--config FILE] [--profile-dir PRIVATE_DIR] [--wait-seconds N] [--retry-held-ego] [--import-drain] [--live-status]` | `managed` selects both stages. Explicit existing PHY required; Ego requires an existing protected profile directory (reuse the same directory on resume). Wait defaults to 300 seconds, 1..86400. | Native owner workers, with separate REL and PHY grants and configured model policy. Status is read-only durable audit and accepted Ego completion metadata. Run reports scheduled quiescence, interruption or wait expiry; non-quiescent runs fail the exit status and retain checkpoints. No transcript, summary bodies or secrets are printed. |
| `rel search PATH --query TEXT --mode lexical\|hybrid\|semantic [--config FILE] [--limit N] [--embedding-route LABEL] [--time-basis source|mentioned --from RFC3339 --before RFC3339]` | config optional; temporal flags are all-or-none and `--before` is exclusive; limit defaults from retrieval policy | Lexical search runs without provider config. Hybrid and semantic search use a compatible configured embedding when required. Semantic mode scans the available Memory vectors exactly and reports `semantic_routing: "global_exact"`. Invalid modes return `--mode must be lexical, hybrid, or semantic`. Pass `--scope archive` with `--mode hybrid` for Archive fragment results. The default scope is `memory`. Temporal results include the normalized filter and matched evidence. |
| `rel query PATH --query TEXT --config FILE [--embedding-route LABEL] [--time-basis source|mentioned --from RFC3339 --before RFC3339]`; `rel interact PATH [--config FILE] [--commands JSONL]` | interact may read commands from stdin; config defaults per runtime rules | Query performs configured retrieval. Interact maintains one local session for the process; see JSONL protocol below. |
| `rel memory list PATH [--cursor JSON] [--limit N]`; `get PATH MEMORY_ID [--revision N]`; `provenance PATH MEMORY_ID`; `history PATH MEMORY_ID` | page limit uses `MAX_MANAGEMENT_PAGE_ITEMS`; history supports `--cut N`. `memory add` requires `--title`, `--content`, `--category`, `--type`; optional `--request-id` requires stable `--created-at-ns`. | Bounded inspection and direct user-origin create. Memory IDs are 64 hex chars. Current `get` includes `freshness` for admitted, unarchived REL Memories. Invalid cursor/ID, stale cut and unauthorized owner produce typed errors. |
| `rel archive conversations PATH [page flags]`; `branches PATH CONVERSATION_ID [page flags]`; `show PATH CONVERSATION_ID LEAF_NODE_ID [page flags]`; `turn PATH CONVERSATION_ID NODE_ID` | page flags: `--cursor JSON`, `--limit N` | Reads bounded conversation/branch/transcript data; archive selectors are exact IDs. |
| `rel graph neighbors PATH NODE`; `rel graph edge PATH SOURCE_NODE TARGET_NODE RELATION` | both accept `--cursor JSON`, `--limit N` | Node is a 64-hex Memory ID, `memory:HEX`, or `entity:HEX`. Relation is `topical`, `factual`, `causal`, `recurrent`, `references`, `duplicate_of`, `supersedes`, `structural_parent`, `entity_association`, or `principal_association`. Graph inspection is distinct from agentic traversal. |
| `rel entity list PATH`, `rel relationship list PATH`, `rel community list PATH`; `entity get PATH ID`, `relationship get PATH ID` | list/detail pages accept `--cursor JSON`, `--limit N` | Bounded semantic inspection. IDs are 64-hex. |
| `rel community recompute PATH [--apply]` | previews with read access by default. `--apply` mounts a writer and recomputes from the current REL | JSON `result` includes eligible and assigned counts, Community count, size histogram, modularity, and membership SHA-256. Apply returns the accepted generation and whether it changed. A stale apply can be retried against the current REL. |
| `rel conversation feed\|status\|finalize\|cancel\|checkpoint\|stream PATH CONVERSATION_ID SUBMISSION_ID --state-dir DIR ...`; `rel conversation episode PATH CONVERSATION_ID BRANCH_ID NODE_ID` | `feed`: `--revision N`, `--content TEXT`; `cancel`: `--revision N`; `finalize`: `--revision N`, `--branch ID`, optional `--parent ID`; `status`/`checkpoint`: no extra flags; `stream`: `--after N` default 0 and `--limit N` default 16, range 1..64. `--state-dir` is required for queue operations. | Operates the local durable conversation queue and stream state. `dispatch`, `reconcile` and `cancel-host` are Unsupported without a registered trusted conversation host. Invalid revision, stream bound or missing operation arguments are typed input errors. |
| `rel dependency list PATH` | read-only source mount | Direct declaration and generation. |
| `rel dependency replace PATH --expected-generation N` | repeatable `--dependency PATH` sets direct dependencies. Repeatable `--mount-rel PATH` supplies extra read-only mounts | Publishes one declaration or returns the existing generation for an identical set. Zero dependency flags clears the set. |
| `rel dependency resolve PATH` | repeatable `--mount-rel PATH` grants read access to those mounts | Ordered owner IDs, with the primary REL last. |
| `rel context inspect\|plan\|checkpoint PATH CONVERSATION_ID LEAF_NODE_ID` | optional `--byte-budget N` defaults to 65536. Repeat `--mount-rel PATH` to supply dependency RELs. `checkpoint` requires `--summary-file FILE` | Bounded transcript and inherited Ego evidence. The summary must be valid UTF-8 and fit the computed budget. |
| `rel source status PATH --import ID`; `rel history memory PATH MEMORY_ID [--cut N]`; `rel history archive PATH [--offset N] [--limit N]`; `rel history proof PATH` | archive offset defaults 0, limit 128 | Read-only import source, historical Memory, archive and proof projections. `phy memory list|get|provenance|history PATH ...` reads PHY memories; `provenance` may take `--rel REL_PATH`, history accepts `--cut N`, and all list/detail page operations accept `--cursor JSON` and `--limit N`. |
| `rel rewrite SOURCE DEST --policy FILE [--dry-run] [--profile HEX ...] [--include-memory HEX ...] [--exclude-memory HEX ...]` | repeatable profile/include/exclude flags replace/extend policy selectors as implemented | `--dry-run` returns plan only. Execution verifies copy input and creates a new destination; no replacement. Invalid policy JSON returns `invalid rewrite policy`. |
| `rel prune memory\|archive\|entity\|relationship SOURCE DEST ID...`; `rel repair SOURCE DEST --keep-profile HEX...`; `rel reclaim SOURCE DEST`; `rel reconcile LEFT RIGHT DEST` | prune requires at least one non-option target; repair requires one or more repeatable `--keep-profile` IDs | Verified copy maintenance; destinations are create-only. Source owners must satisfy quiescence/plan requirements. No command rewrites in place. |
| `config show`; `config verify [--online [--route LABEL]]`; `config credential ...`; `config model set-ROUTE\|clear-ROUTE ...` | config path defaults `reliquary.cfg`; `--route` requires `--online` | Offline verify validates locally only. Online verify sends synthetic probe input. Credentials are not printed. Route options are listed below. |

`[page flags]` means the exact optional pair `--cursor JSON` and `--limit N`; unsupported flags and duplicate nonrepeatable flags fail. See `cli/src/inspection.rs` and `cli/src/semantic_inspection.rs` for operation-specific positional arity.

At the `entity-resolution` cutoff an open import returns `ok: true`, a complete `entity` stage, and `report.state: "incomplete"`. The source remains staged and can later resume the full plan with `--until ready`.

To queue multiple native file exports without model calls, stage A and run
`rel work close A.rel --import ID_A --stage archive`. Stage the next source
into the same REL. To process an earlier closed batch, close any later
currently staged batch at Archive and use `rel work resume A.rel --import ID_A`
with the usual configured processing route. Resume in Archive order. Use
`rel work status A.rel` to discover retained batch IDs and states, or
`--import ID_A` to see that batch's pending Episode counts. `archive_closed`
is not `completed`. Only the Archive stage before semantic processing is
currently closable; ordinary owner writes remain fenced while deferred
imports exist.

For local file imports that need Archive search, run `rel archive build PATH --config FILE`. Include `--import ID` when the source is staged in an open import epoch. The command embeds accepted Archive fragments and returns the active generation. `rel archive status PATH` lists active generations at the current Archive cut and uses no provider calls. An empty `generations` list means the current cut still needs Archive vector publication.

With ordinary bounded invocations, a retryable dependency failure returns `report.state: "deferred"` and a `retry` diagnostic. A subsequent processing invocation reuses the saved checkpoints and can claim a delayed Insomnia Episode when `next_retry_ms` has elapsed.

For a native import, use `rel process PATH --import ID --until ready --wait` to let the same job continue through all eligible Insomnia batches. The explicit stage target `entity-resolution` also supports `--wait`. The default bounded processing behavior is unchanged without this option; `rel import --process` uses unattended Insomnia processing. The episode cap controls the batch, not total work, in wait mode. Independent work continues despite isolated holds; a hard provider refusal stops the route, transient provider pauses honor the longest observed delay, and per-Episode automatic retries stop at 12 durable claims. Completed work is reused on explicit restart. Stop with Ctrl-C; no shell watchdog is required for timed Insomnia retries. Standalone rel process --wait returns later-stage deferrals; rel import --process and rel work lifecycle instead persist and retry classified subsequent stages within their bounded budgets.

`rel work resume PATH --import ID --episode EPISODE --saved-only` revalidates the saved proposal against the exact authorized Episode, evidence, configured extraction model and destination before atomically claiming that held Episode. This mode never sends inference requests or starts subsequent stages. A previously completed target returns its existing receipt without another write; an invalid, missing or unrelated target is rejected. Use the ordinary explicit episode retry (without `--saved-only`) when new inference or permitted existing route changes are necessary. No unrelated Insomnia Episode is selected by an explicit target.

`rel work status` reports the exact due count, a bounded outstanding Episode list with durable attempt counts, remaining automatic attempts for native import work, next eligible delays, saved-checkpoint presence, and a separate retry-exhausted count. Held or exhausted work does not qualify as complete. Outstanding entries also expose an allowlisted diagnostic_code and optional provider_status, never raw provider output. Local extraction schema, evidence rejection and unclassified extraction failures are separate from transport and provider envelope failures. A confirmed route-wide refusal survives restart; explicitly retry the held Episode only after repairing the route or credentials.

`rel process` and `rel work resume` accept `--live-status`. The process emits and flushes `live_status` JSON lines to stderr at start, one-second heartbeat, observed stage transition and terminal observation, including when a count has not changed. Each line includes a `status` snapshot for the REL job it owns and the separately authorized `destination_status` snapshot for a supplied PHY. Dream's `native_dream` counts are Memory sources settled in the durable first-pass ledger, not provider requests. Its pair subcounts cover the current fixed capture only; no active capture is represented by null. An unobserved/unknown count is absent, not zero. The usual `processing_progress` records and final stdout JSON report remain available. Inspect a hosted job from its host's operator view. When an archive is closed, `reliquary rel dream status FILE --import ID [--phy FILE] --json` reports the named native import rather than unrelated LIVE targets; REL and authorized routed PHY counts remain separate, and null denotes an unavailable denominator. [Live work API](../public-product-api.md#live-work)

A provider refusal such as HTTP 403 emits a JSON processing receipt with ok false, report.state held, report.blocked (including the actual stage, route, safe category and retryability) and no report.retry. This is a blocked scope rather than a successful import or an automatic retry target. The caller can retain the receipt; the accepted owner stages/mentions/vectors remain durable. Resume explicitly after reviewing the provider refusal. No arbitrary provider response text or unvalidated identifier is returned.


The terminal `live_status` line carries a failed endpoint's safe diagnostic when available. If an Insomnia claim pauses the drain, an in-flight claim that finishes successfully does not clear the pause: the terminal report is `deferred` with the provider reason and retry delay even when other episodes are still pending. A hard provider block takes priority and is reported as `held`. Queue consumers should schedule a checkpoint retry only for retryable diagnostics, honoring the reported delay.

For Archive hybrid search, run `rel search PATH --mode hybrid --scope archive --query TEXT` with a configured embedding route compatible with the REL's active Archive vectors. The response includes the generation, text coverage, lexical and cosine scores, and the conversation and node IDs for each hit. A passage hit also reports `passage.parent_fragment_id` plus the zero-based UTF-8 offsets `passage.start_byte` in the first turn and `passage.end_byte` in the last turn. The end offset is exclusive. Run `rel archive index PATH` on a writable REL to persist indexes for its active Archive generations. It reports `added_bytes` for each generation and needs only the stored Archive data. Search uses a matching persisted index after reopen. A query on an unindexed generation builds in memory.

The CLI accepts explicit RFC3339 bounds for temporal Archive search. Embedded chat hosts can instead resolve natural-language dates using the Root API with an admitted request time and IANA calendar zone. [Temporal search in the Root API](../public-product-api.md#temporal-search)

`rel process` and `rel dream run` use fixed-pool Dream when processing Memories. Rerun the same command to resume an interrupted import or live pass from its saved owner results. Use a CLI build that supports the fixed-pool records once a REL or PHY contains them. [Owner recovery](../architecture/owner-session.md#fixed-pool-dream-recovery)

Owner-local passphrase prompts use the terminal with echo disabled. Commands that accept `--stdin` read one passphrase line from a trusted input stream. The passphrase stays out of the command arguments and JSON responses. Local Memory and Archive commands prompt when mounting a portable REL.

## Protected RELs and the governing service

The service holds one governance profile, serves its registered PHYs, and opens plain, passphrase-protected, and service-managed RELs. CLI inspection uses the same service API as host integrations. Use a registered owner ID or an encrypted REL path to address an owner through the service.

| Command | Behavior |
| --- | --- |
| `governance <CONFIG> initialize-standalone <SCOPE_ID> <REL_ID> <PHY_ID>` | Verify the owner's Google sign-in and create a policy catalog for the registered PHY and initial General REL. |
| `governance <CONFIG> provision-keys` | Provision the profile key and confirm the owner-held recovery secret at the terminal. |
| `governance <CONFIG> convert <SOURCE>` | Install a service-managed encrypted copy of a quiesced source in the profile's private `custody` directory. |
| `governance <CONFIG> enroll <SOURCE>` | Enroll a registered plain or passphrase-protected REL from custody. For a portable file the owner enters the passphrase once and the service retains its wrapped data key. |
| `governance <CONFIG> create <REL_ID> [--plain]` | Create a REL for an owner already registered in policy. Choose `--plain` for a plain file. The default uses managed encryption. |
| `governance <CONFIG> serve` | Start the profile-local service under the account that owns its directory and keys. |
| `governance <CONFIG> info <PATH_OR_ID> <SCOPE_ID>` | Verify standalone sign-in and inspect the registered REL through the running service. |
| `governance <CONFIG> verify <PATH_OR_ID> <SCOPE_ID>` | Verify the owner stream and accepted logical history with the explicit verify grant. |
| `governance <CONFIG> repair-tail <PATH_OR_ID> <SCOPE_ID>` | Apply a lease-bound repair of a torn append with the explicit repair grant. |
| `governance <CONFIG> operate <PATH_OR_ID> <SCOPE_ID> <JSON_OPERATION>` | Invoke a supported governed operation with the same scope and sign-in checks. |

The JSON configuration names `profile_id`, `directory` and `policy`. Use a service-account-only directory. Paths are resolved relative to the configuration file. Optional `handoff_key_file` refers to the separate profile key shared with a trusted host for login assertions. Configure `google_client_id` and, if required, `google_client_secret_file` for standalone sign-in. `phys` maps registered PHY owner IDs to their existing files. `runtime_config` selects the service's configured retrieval routes. On Windows, the CLI and service use the same user and login session for the local pipe.

Use `governance <CONFIG> backup <DEST>` to back up a profile with provisioned wrapping custody. Backup seals the policy and keeps owner files in their installed modes. Restore into a new directory with `governance <CONFIG> restore <BACKUP>` and a `policy` path of `policy.sqlite3` inside that directory. Use `review-restored` to inspect the recovered policy and `approve-restored <REVISION>` to reopen admission for the reviewed revision. `rotate-keys` rewraps the profile's existing keys. Recovery uses the separately stored owner secret at the local terminal.

The normal `rel info` command reports the locked header's owner and key IDs. A managed REL also reports its profile and uses the service for authenticated owner access. [Profile governance](../architecture/governance.md)


## Standalone setup and MCP

`setup` sends prompts and import follow-up commands to stderr. Its stdout JSON contains the absolute command and arguments for the selected workspace. It displays a read-only or writable choice, and stages an explicitly selected export using the existing import command. The real import ID is included in the follow-up commands.

`mcp` starts the MCP stdio transport directly. Stdout is reserved for JSON-RPC. Interactive secret and passphrase prompts write to stderr so stdout remains reserved for JSON or MCP stdio framing. The process keeps its admitted local scope until disconnect. Exact tool references are usable immediately when the selected owner authorizes them. Tool errors carry the same safe diagnostic and operation reference fields as the CLI. A governed launch signs in through the service in the browser. A direct launch with a portable REL needs a terminal for the passphrase prompt. [MCP workflow](../operator-workflow.md#connect-a-standalone-mcp-client) · [Standalone product operations](../public-product-api.md#standalone-tool-operations)

## Configuration commands

`config show` reports `model_advisories` for explicitly selected retired default model IDs, with the affected route and its suggested replacement command. That inventory does not rewrite configurations. Use `config verify --online --route LABEL` for a synthetic provider-readiness probe; a failed model probe names the selected route and model and points to the explicit `config model set-ROUTE` command.

- `config credential list`
- `config credential add-api-key ID [--stdin]` — otherwise prompts without echo; ID and key are not echoed in JSON. `--stdin` reads at most 64 KiB of one line.
- `config credential login-codex ID` — prints device verification URL and user code to stderr.
- `config credential refresh-codex ID`
- `config credential remove ID`
- `config model set-ROUTE --model MODEL --credential ID [--provider openai-codex|openai-ready] [--url URL] [--reasoning none|minimal|low|medium|high|xhigh|max]`
- `config model set-embedding --model MODEL --credential ID --dimensions N [--provider openai-codex|openai-ready] [--url URL] [--normalization l2|none]`
- Decision routes (`general-decision`, `entity-resolution-decision`, `memory-retrieval-decision`) require `--model`, `--credential` and `--url`.
- For each supported route, `config model clear-ROUTE` removes it. Route names are `general`, `memory-context`, `insomnia`, `insomnia-metadata`, `entity-extraction`, `general-decision`, `entity-resolution-decision`, `memory-retrieval-decision`, `entity-resolution`, `dream`, `embedding`. `memory-context` accepts the structured completion options used by `general`.

For a managed Perception session, use `config model set-general-decision --model MODEL --credential ID --url URL` with a native endpoint that supports the choice contract. General and Embedding supply discovery, synthesis and receptors. [Configured runtime](../configured-runtime.md)

## Interactive JSONL

`rel interact PATH [--config FILE] [--commands JSONL]` reads one JSON object per line and emits one reply per request. Records require `request_id` and `command`. Commands are `query`/`refine` with `text`; a JSONL query may also include `temporal_filter` with `basis`, `from` and `before` RFC3339 offset values. Commands also include `traverse` with one to ten `memory_ids`, `show`/`source`/`neighbors` with `memory_id`, plus `status`, `new-turn` and `quit`. Temporal CLI options must be supplied together; the upper `--before` bound is exclusive. Extra fields are rejected. Input lines are bounded at 16 KiB; invalid UTF-8/JSON, missing fields and unknown commands produce per-request errors. Query/refine/traverse share process-local state; ending the process ends that session.

```jsonl
{"request_id":1,"command":"query","text":"How does the service handle movement?","temporal_filter":{"basis":"source","from":"2026-11-20T00:00:00-08:00","before":"2026-11-21T00:00:00-08:00"}}
{"request_id":2,"command":"refine","text":"Focus on server-side requirements"}
{"request_id":3,"command":"new-turn"}
{"request_id":4,"command":"quit"}
```

## Shared parser errors

Declared options are accepted once unless explicitly repeatable. Missing values, duplicate flags, unknown flags and missing positionals fail before a file is opened or state is mutated. Common messages include `missing required positional argument`, `unexpected CLI argument: FLAG`, `duplicate CLI option: FLAG`, and `missing value for FLAG`. Unsupported command families/operations produce `kind: unsupported`; malformed input produces `kind: invalid_input`. The error kind is the machine-facing discriminator; message text is diagnostic, not a versioned enum contract.

## Runtime policy commands

Use `--config FILE` before `config`. The CLI reads an existing profile or starts with an empty profile for a new path. Save a UTF-8 [preset](../configured-runtime.md#runtime-policies) locally. Commands print JSON.

```text
reliquary config describe
reliquary config schema
reliquary config show --effective [--owner ID]
reliquary config explain SYSTEM_OR_OPERATION [--owner ID]
reliquary config preview --file policy.json [--owner ID]
reliquary config import --draft --file policy.json [--owner ID]
reliquary config diff --revision 0 [--owner ID]
reliquary config apply --file policy.json --expected-revision N --digest HASH --request-id ID
reliquary config history
reliquary config rollback --revision R --expected-revision N --digest HASH --request-id ID
reliquary config export
reliquary config contract list
reliquary config contract show OPERATION_OR_ID@REVISION
reliquary config contract fork dream.verify --id checked-links --revision 2
reliquary config contract validate --file contract.json
reliquary config contract test --file contract.json [--schema schema.json] [--reply reply.json]
```

Use `config schema` for a JSON Schema for editors. Preview additionally checks bounds across fields and route capabilities. The draft is the input file. Preview, diff and draft import leave CVCFG unchanged. Use the returned current revision and target digest for apply or rollback. Reusing an ID with changed arguments fails. Export omits owner bindings and credentials. It includes custom contract text, examples, model names and aliases. Review before sharing. Use `contract show dream.verify` to inspect the built-in prompt and schema. Contract test supplies the built-in Dream schemas and enforces the built-in verifier signals. For other operations provide a synthetic schema. Mapping success alone cannot establish evidence validity.

`rel process` accepts `--manual-system` with one of `insomnia`, `dream`, `entity_extraction`, `entity_resolution`, `archive` or `vectors`. This admits a manual stage for the invocation. Keep its prerequisites available. Automatic stages remain eligible.

## Related docs

- [License for redistributing the CLI](../../README.md#license)
- [Reference index](INDEX.md)
- [Operator workflow](../operator-workflow.md)
- [Configured runtime](../configured-runtime.md)
- [Public product API](../public-product-api.md)

## Notes

The command dispatch and help text are in `cli/src/main.rs`; parsing and per-family behavior are implemented in `cli/src/{parse,commands,config_command,operational,import_command,retrieval_command,inspection,semantic_inspection,conversation,rel_dependencies,context_source}.rs`. Contract coverage is in `cli/tests/cli.rs`, `cli/src/operational_tests.rs` and `cli/tests/g4_corpus.rs`. This page is a human reference; the current `--help` and parser source determine exact behavior on any later revision.


## Managed Perception and Ego

After a native import reaches `ready`, use the same processed REL and its enrolled PHY:
```text
reliquary rel managed run project.rel --phy personal.phy --profile-dir private-profile --config reliquary.cfg --wait-seconds 3600 --import-drain
reliquary rel managed status project.rel --phy personal.phy
```
The command does not create a PHY, select one by name, start Dream or Identity, or mark the import ready. Existing writer leases must be released before mounting both owners. The profile directory must already be protected by the operator (on Unix, group and other permission bits must be clear); it contains the existing Ego pending-work database and should be reused for retries. On Windows, restrict its ACL to the intended profile. Status requires no inference or profile directory and exposes only durable metadata. An exhausted REL Ego verification is held after four invalid responses on the same captured request. Other owner work continues; the result includes the held Verification stage, reason category and attempt count (without evidence or response text), never success while held. After review, re-run the same scoped command with --retry-held-ego to reset only the selected REL’s exhausted verification for its sealed ready run, using the same protected profile and configured route. Accepted synthesis, vectors and previous verification stages are reused. The standalone token counter uses a conservative UTF-8 byte upper bound for Ego summary budgeting, not provider billing usage.

`perception` and `ego` select an individual stage. `managed` shares native audit machinery where routes support it. A successful run reports observed scheduled quiescence, not a promise that all future or sub-cadence work is complete. `*_ego_current` separately indicates whether a stored completion covers the current source memory and settlement cut. `phy_ego_shared_idle` confirms an accepted completion at the shared audit frontier and, if newer changes exist, a completely counted window below the five-distinct-Memory refresh cadence; a waiting shared Ego worker may therefore be quiescent without being exact-current. Pending Observation review retries, other retry waits and holds are not success; the command stops after the wait budget or Ctrl-C, drains in-flight worker calls and preserves durable progress. A provider call already in progress may extend actual exit time. Owner policy Off or Manual without explicit existing authorization is refused; this command never silently overrides policy.

For an import continuation select `--import-drain` on the managed or Ego run to refresh the shared PHY even below its routine audit cadence. The four owner/stage dispositions distinguish held, pending, completed, and no eligible work. Existing REL eligibility and routine cadence remain unchanged. Select `--live-status` to receive flushed JSON records on stderr at start, stage transitions, roughly every second during the run, and at terminal disposition. REL and PHY live snapshots report their native Perception, Audit and Ego states separately, including available counters, retry timing and diagnostics. The terminal receipt includes durable audit status; stdout remains the ordinary final JSON result.

The managed continuation checks all selected owner/stage routes and owner policies before starting workers. Missing routes return `blocked_configuration`, disabled/manual policy returns `disabled`, and otherwise available stages remain `pending` rather than silently running a partial operation. The command exits nonzero with a content-free JSON receipt.

Perception stage completion uses durable observation and settlement clocks, including recurring audits. A missing embedding route blocks REL Ego (which embeds topic evidence), but not PHY Ego synthesis itself.


### Durable import lifecycle

A native file import with rel import --process records an authenticated, exact import lifecycle in the existing private profile directory selected with --profile-dir, or the private .reliquary-import-state directory beside the configuration. The lifecycle is separate from the owner file format and never contains source text, prompts, responses, credentials or Memory bodies. Select --managed (both Perception and Ego), --perception, or --ego together with the authorized --phy when those stages are requested. Native processing completes first; a held native Episode cannot falsely advance the managed plan. Staged Archive close remains explicit and cannot be resumed by an unattended plan just because the process restarted.

Use rel work lifecycle PATH --import ID with the same profile, PHY and managed flags to resume without the original source. Ctrl-C persists a pause; --resume-paused is an explicit corrective action, not a retry-budget reset. --lifecycle-status reports the journal and current Insomnia counts. Provider failures advance only when classified retryable, honoring their absolute deadline and a bounded four-failure budget per later stage. Insomnia retains its durable 12-attempt per-Episode policy. A hard provider block or unknown hold does not enter the retry loop. The final completion receipt is verified against the actual native/managed owner status. No shell watcher is required. Governed accepted copied imports use the same native lifecycle under the existing registered-source recovery actor and durable source controls.

The lifecycle response retains the native processing report in processing.report on rel import --process (or report on rel work lifecycle), alongside the lifecycle status. A terminal reopened plan with no new native attempt reports null rather than inventing a new processing receipt. Completed managed observation/settlement cuts and Ego revisions are retained as historical receipt evidence; subsequent unrelated owner changes do not nullify an accepted earlier import.
Explicit managed import drain refreshes both the REL and PHY Ego summary when their exact cut changes, even below ordinary recurrence cadence. The shared REL audit must have reached durable idle before the independent backfill runs; an already-current summary does not repeat.

The lifecycle --wait-seconds limit applies once to the managed portion of an invocation, across both stages and waiting on retry deadlines; native processing and required worker shutdown/drain are excluded. Expiry returns Deferred with the exact phase and existing retry deadline intact for subsequent resume.

For a completed foreground import, `rel work lifecycle PATH --import ID --background` resumes one eligible durable background cohort with the same profile, PHY and selected managed plan. The original foreground receipt never changes; the separate background status reports current native completion, due/held/retrying work and per-owner managed reconciliation. `--lifecycle-status` is read-only and also exposes the exact original native foreground exception IDs. Without a resident host an exited standalone CLI leaves tails durably pending; reopen/resume the same owner when due. The governed resident host polls eligible canonical tails under existing authorization and stop policy. A held Perception owner defers its corresponding Ego dependency, not unrelated eligible owner work.
