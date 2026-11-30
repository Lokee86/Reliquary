# Reliquary

## Purpose

Reliquary is an embedded, file-backed memory library. The Rust product package is `reliquary-memory`; the separate `reliquary` executable is a local operator client. REL files hold project conversation history and semantic memory. PHY files hold a separate private memory owner.

## Overview

The supported runtime reads and writes current REL 2.1 and PHY 2.1 files through opaque `Rel` and `Phylactery` handles. Hosts mount owners in `Gateway`, authenticate an `Instance`, and use grant-checked product operations. Internal stores and writable containers are not public API. Provider routes and credentials are loaded from the existing binary `reliquary.cfg` configuration.

## Getting started

Prerequisites: Rust toolchain supporting edition 2024, a local filesystem path for the owner files, and configured provider credentials for workflows that invoke inference.

Build the standalone command line program:

```powershell
cargo build --manifest-path cli/Cargo.toml --locked
```

Create a REL and inspect it without contacting a provider:

```text
reliquary rel create project.rel --scope project
reliquary rel info project.rel
reliquary rel verify project.rel
```

Expected result: each successful invocation writes one JSON object to stdout. A failed or incomplete requested operation exits nonzero and writes a JSON error to stderr. If a command needs model routes, configure them and run `reliquary config verify` first. See the [operator workflow](docs/operator-workflow.md) for import, processing, search, inspection, configuration and recovery steps.

## Product surfaces

- Rust library and opaque owner/host API: [Public product API](docs/public-product-api.md)
- CLI command grammar and errors: [CLI reference](docs/reference/cli.md)
- Provider configuration and key handling: [Configured runtime](docs/configured-runtime.md)
- Operator workflows and recovery: [Operator workflow](docs/operator-workflow.md)
- Contributor workflow: [Development workflow](docs/development/workflow.md)
- Documentation navigation: [Documentation index](docs/INDEX.md)
- Canonical architecture: [System](docs/architecture/system.md), [storage](docs/architecture/storage.md), [owner session](docs/architecture/owner-session.md), [application](docs/architecture/application.md), [semantic processing](docs/architecture/semantic-processing.md), [gateway](docs/architecture/gateway.md), [Switchboard](docs/architecture/switchboard.md)

## Benchmarks and case studies

- [Space Rocks: project-memory retrieval](docs/acceptance/context-retrieval-benchmark-2026-11-28.md) (November 2026). On a project archive of 55,724 turns, the agent with the full Memory toolkit answered all three questions correctly within 150 seconds each. With Archive search and source reads alone, it answered one and timed out on two. For the hot-lane question, both arms found the right rule; the Archive-only agent kept looking for a later revision, while the full-tool agent answered in five calls. This is a paired case study of the full toolkit, not a graph-only ablation.
- [LoCoMo](https://github.com/snap-research/locomo) (August 2026, Reliquary Archive only). Iterative Archive search returned **93.48% exact-turn evidence recall** on completed questions, versus **72.45%** for the recorded one-shot Archive baseline. On the standard 1,540-question non-adversarial subset, the run scored **58.50% token F1** end to end, counting mechanical failures as zero. Insomnia, Dream, Ego, and extracted Memories were disabled. Some harness fixes were applied during the run, with only outstanding cases retried.
- [LongMemEval-S](https://github.com/xiaowu0162/LongMemEval) (August 2026, predecessor Continuity). The Sol reader with a DeepSeek V4 Flash retrieval controller recorded **460/500 (92.0%)** end-to-end by majority judging. A separate direct-reader run returned at least one required source in **499/500 (99.8%)** cases and scored **448/500 (89.6%)** end to end. The 92.0% run combined six source runs, including retries; its uncommitted code changes were not archived, and one judge's labels were reconstructed.

The August figures come from the historical `continuity-benchmarks` archive (`locomo/RESULTS.md` and `longmemeval-v1/RESULTS.md`). They describe the recorded configurations, not the current release or a common leaderboard comparison.

## Limits

The normal runtime supports current REL 2.1 and PHY 2.1 files. It does not read REL 2.0/FRS07 or provide the offline converter. Reliquary is an embedded library and local CLI, not a network service or daemon. Provider readiness checks are distinct from provider calls; only `config verify --online` sends synthetic probe requests. Search and display are inspection operations and do not assert that a host consumed a Memory.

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
