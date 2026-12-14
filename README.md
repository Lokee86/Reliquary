# Reliquary

Reliquary lets AI assistants recall past conversations, decisions, and preferences across sessions using files you control.

## Quickstart

Connect Reliquary to a workspace you want to keep using.

- **Hermes** — Install the plugin and connect your profile in **Setup**. Use **Sources → Import Existing Sessions** to bring over a conversation, or let the plugin capture eligible new chats as you work. [Hermes setup](https://github.com/Lokee86/reliquary-hermes#overview-and-installation)
- **Mercury** — Select Reliquary for your profile, configure its model routes, and start a chat in your project. Mercury captures eligible new chats in the project's memory file. [Mercury setup](https://github.com/itsflownium/mercury-hermes-rust-rewrite/blob/main/crates/gateway/README.md#reliquary-enrollment-and-capture)

Once that history has been processed, open another chat in the same workspace and pick up a real decision or task from the earlier conversation.

### Standalone CLI

Download the **Reliquary executable** for your platform from the standalone release assets. Run `reliquary setup` to connect an existing REL or create a workspace for work you want to keep. Setup prints the launch configuration for an MCP client. [Releases](https://github.com/Lokee86/Reliquary/releases) · [Standalone setup](docs/operator-workflow.md#connect-a-standalone-mcp-client)

For a source build, use a Rust toolchain that supports edition 2024.

```powershell
cargo build --manifest-path cli/Cargo.toml --locked
```

The source-built executable is in `cli/target/debug` by default. Use its full path or add that directory to your PATH.

- **Already have a REL?** Search it for something you want to pick up again and follow a result back to its source. [Search and inspect](docs/operator-workflow.md#search-and-inspect)
- **Bringing history from ChatGPT?** Create a REL for the work, configure your models, and import a date range from your conversation export. Once processing finishes, search that history. [Create an owner](docs/operator-workflow.md#create-and-check-owners) · [Configure providers](docs/operator-workflow.md#configure-providers) · [Import and process](docs/operator-workflow.md#import-and-process-a-source)

## Glossary

- **REL** — A workspace memory file that holds conversation history and saved knowledge.
- **Phylactery (PHY)** — Your private memory owner, stored in its own file.
- **Archive** — The original conversation turns Reliquary can search and cite.
- **Memory** — A fact, decision, preference, or other piece of knowledge saved for recall.
- **Observation** — A Memory that records a conclusion checked against its evidence.
- **Memory Context** — Finds relevant Memories and their sources when an assistant asks a question.
- **Echo** — Tool calls and other execution evidence linked to the original conversation turn.
- **Insomnia** — Extracts Memories from saved conversations and keeps track of their sources.
- **Dream** — Connects related Memories and identifies repeats or newer information that supersedes older facts.
- **Perception** — Creates Observations and revisits them when evidence changes.
- **Ego** — Brings together standing instructions, preferences, and memory summaries for the assistant.
- **Freshness** — A score that helps prioritize Memories based on their age and confirmed use.
- **Chronos** — Interprets dates and time windows in searches.
- **Switchboard** — Holds the model settings and protected provider credentials.
- **Gateway** — Opens memory files for an app and checks what it may read or write.
- **Instance** — The authenticated handle an app uses to request work from Reliquary.

## Overview

Reliquary is an embedded, file-backed memory library. The Rust product package is `reliquary-memory`. The separate `reliquary` executable is a local operator client. REL files hold project conversation history and semantic memory. PHY files hold a separate private memory owner.

New RELs use 2.2. Existing 2.1 RELs keep their version until the first authorized [conversation move](docs/public-product-api.md#conversation-moves). Upgrade all readers before moving shared chats.

The supported runtime reads and writes REL 2.1 and 2.2 and PHY 2.1 files through opaque `Rel` and `Phylactery` handles. Hosts mount owners in `Gateway`, authenticate an `Instance`, and use grant-checked product operations. Internal stores and writable containers are not public API. Provider routes and credentials are loaded from the existing binary `reliquary.cfg` configuration.

Each successful one-shot CLI invocation writes one JSON object to stdout. A failed or incomplete operation exits nonzero and writes a JSON error to stderr. For model-backed commands, configure the required routes and run `reliquary config verify` first. [Operator workflow](docs/operator-workflow.md)

Inspect worker counts, system modes and owner overrides with `reliquary config show --effective`. Preview a JSON preset with `reliquary config preview --file policy.json` before applying it. The first apply upgrades the configuration file to CVCFG 1.1. [Runtime policies and editable inference contracts](docs/configured-runtime.md#runtime-policies)

## Product surfaces

- Rust library and opaque owner/host API: [Public product API](docs/public-product-api.md)
- CLI command grammar and errors: [CLI reference](docs/reference/cli.md)
- Provider configuration and key handling: [Configured runtime](docs/configured-runtime.md)
- Operator workflows and recovery: [Operator workflow](docs/operator-workflow.md)
- Contributor workflow: [Development workflow](docs/development/workflow.md)
- Documentation navigation: [Documentation index](docs/INDEX.md)
- Canonical architecture: [System](docs/architecture/system.md), [storage](docs/architecture/storage.md), [owner session](docs/architecture/owner-session.md), [application](docs/architecture/application.md), [semantic processing](docs/architecture/semantic-processing.md), [gateway](docs/architecture/gateway.md), [governance](docs/architecture/governance.md), [Switchboard](docs/architecture/switchboard.md)

## Benchmarks and case studies

- [LoCoMo](https://github.com/snap-research/locomo) (August 2026, Reliquary Archive only). Iterative Archive search returned **93.48% exact-turn evidence recall** on completed questions, versus **72.45%** for the recorded one-shot Archive baseline. On the standard 1,540-question non-adversarial subset, the run scored **58.50% token F1** end to end, counting mechanical failures as zero. Insomnia, Dream, Ego, and extracted Memories were disabled. Some harness fixes were applied during the run, with only outstanding cases retried.
- [LongMemEval-S](https://github.com/xiaowu0162/LongMemEval) (August 2026, predecessor Continuity). The Sol reader with a DeepSeek V4 Flash retrieval controller recorded **460/500 (92.0%)** end-to-end by majority judging. A separate direct-reader run returned at least one required source in **499/500 (99.8%)** cases and scored **448/500 (89.6%)** end to end. The 92.0% run combined six source runs, including retries; its uncommitted code changes were not archived, and one judge's labels were reconstructed.

The August figures come from the historical `continuity-benchmarks` archive (`locomo/RESULTS.md` and `longmemeval-v1/RESULTS.md`). They describe the recorded configurations, not the current release or a common leaderboard comparison.

### Storage footprint

The 75-session RHELM Ellis fixture occupied **20.73 MiB** across one REL and one PHY. SQLite and PostgreSQL each reconstructed both files byte for byte from 45 relational tables, including all revisions and 2,862 embeddings.

| Storage | Exact search | HNSW overhead | Total with HNSW |
|---|---:|---:|---:|
| Reliquary REL + PHY | **20.73 MiB** | — | — |
| SQLite + Vectorlite | 27.50 MiB | 11.59 MiB | 39.09 MiB |
| PostgreSQL + pgvector | 44.11 MiB | 22.40 MiB | 66.51 MiB |

Reliquary searches packed vectors directly. The exact-search column includes the SQL text, history and graph indexes. The [storage report and raw runs](docs/acceptance/storage-footprint-2026-12-13.md) also estimate **26.96 MiB** for a Hindsight-style layout and **68.79 MiB** for a Honcho-style layout at 1,024 dimensions with HNSW. Those models keep current records and omit the full revision history.

On a separate 28-day Archive workload, [Lodestone’s vector benchmark](https://github.com/Lokee86/lodestone/blob/ba67b28a463b63c65e9dbe1120bd8205f1784cdd/docs/development/packed-segment-benchmark.md#L76-L95) measured top-10 p95 latency of **0.839 ms** for packed exact search, **10.998 ms** for pgvector exact search and **0.774 ms** for pgvector HNSW. All three reached 100% recall on the 20 test queries. [Reliquary’s Archive timings](docs/acceptance/local-performance-2026-12-02.md#archive-and-ordinary-recall) cover exact and hybrid queries.

### BEAM 100k

Reliquary scored **66.7416%** on the official rubric and **66.7344%** on independent review of all 400 answers in the December 5 rerun. The previous full run scored **64.8031%** and **65.3613%**, respectively. [Reliquary acceptance record](docs/acceptance/beam-100k-2026-12-05.md) · [Benchmark report](https://github.com/Lokee86/reliquary-benchmarks/blob/b3e860ff9620ea49ae3f27c35aced3a93ee1cb1b/beam/RESULTS-100K-2026-12-05.md) · [Answers, judgments and traces](https://github.com/Lokee86/reliquary-benchmarks/tree/b3e860ff9620ea49ae3f27c35aced3a93ee1cb1b/beam/artifacts/100k-2026-12-05)

### Space Rocks case study

On a real project archive of 55,724 turns, the full Memory toolkit answered **3/3** questions within 150 seconds each, versus **1/3** for Archive search and source reads alone. It also used fewer calls on all three questions: 10 vs. 22, 5 vs. 23, and 11 vs. 17. See the [paired Space Rocks case study](docs/acceptance/context-retrieval-benchmark-2026-11-28.md) (November 2026) for the questions and methods. The comparison measures the full toolkit, not graph traversal in isolation.

## Limits

The normal runtime supports REL 2.1 and 2.2 and PHY 2.1 files. It does not read REL 2.0/FRS07 or provide the offline converter. Reliquary is an embedded library and local CLI, not a network service; optional profile governance runs a local OS-authenticated IPC service (`reliquary governance <CONFIG> serve`). Provider readiness checks are distinct from provider calls; only `config verify --online` sends synthetic probe requests. Search and display are inspection operations and do not assert that a host consumed a Memory.

## License

Reliquary’s first-party source code, including the library and CLI, is licensed under the [Mozilla Public License 2.0](LICENSE) (SPDX `MPL-2.0`). If you distribute a binary containing Reliquary, tell recipients how to obtain the MPL-covered source for the version you ship, including your changes to covered files. Separate files in a larger application can use their own license.

The vendored Quinn code carries its own [MIT](vendor/quinn-proto/LICENSE-MIT) or [Apache 2.0](vendor/quinn-proto/LICENSE-APACHE) license. Other upstream material, including the [engineering standards snapshot](.standards/README.md), retains its upstream terms.

## Related docs

- [Documentation index](docs/INDEX.md)
- [Maintainer map](docs/architecture/maintainer-map.md)
- [Coverage map](docs/development/documentation-coverage.md)
- [Behavioral contract map](docs/development/behavioral-contracts.md)
- [Planning](docs/planning/roadmap.md) and [known limits](docs/limits/current-limitations.md)

## Notes

This page describes the current product surface. Dated acceptance reports and rebuilding specifications under `docs/` are historical evidence; they do not supersede the current guides or imply that a later compliance gate has passed.
