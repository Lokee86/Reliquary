# Hermes setup and standalone Reliquary

Parent index: [Planning](./INDEX.md)

## Purpose

Let a new Hermes user configure usable memory in Setup. Give everyone else a prebuilt Reliquary executable and a way to connect an MCP client to memory from work they care about. Today Hermes asks for an existing embedding config, and standalone users build the CLI from source. The current CLI already supports creating and opening owners, importing real history, configuring providers, and searching the result. [Current quickstart](../../README.md#quickstart) · [Operator workflow](../operator-workflow.md)

## Overview

Switchboard owns provider settings and keys. Hermes presents the setup form and delegates configuration writes to its bundled native host. The standalone executable owns guided setup and the local MCP transport. Both use the existing Root, Gateway and owner-session APIs. A protected REL is opened through the landed governance service with a registered PHY. The service applies the current policy to every operation and keeps protected storage keys.

**Implementation starts after the spec pause is lifted. The standalone Reliquary binary may be built only after governance has landed on Reliquary `main`.** Confirm the actual integrated governance commit and its ancestry in the build source. This applies to developer builds and CI, including trial and packaged builds. A governance worktree, a planning document, or a pending merge is evidence for design only.

## First use

- **Hermes.** Connect the REL and PHY for the profile in Setup, then configure embeddings there. Continue a real project with ordinary capture, or use **Sources → Import Existing Sessions** for a conversation worth carrying forward. Once processed, pick up that work from another chat in the same workspace. [Existing Hermes setup](https://github.com/Lokee86/reliquary-hermes#overview-and-installation)
- **Standalone.** Download and unpack the executable for the machine. Run `reliquary setup` in the terminal to choose an existing workspace or create one for upcoming work. An existing REL can be searched directly. A user who wants to bring in older work can select a date range from a supported conversation export and run the existing import and processing commands. Show the next command and the import ID so work can resume using the existing receipt if interrupted. A new, empty workspace is ready to connect immediately. [Import and process](../operator-workflow.md#import-and-process-a-source)
- **Connect a client.** Setup prints a copyable local MCP launch configuration for the exact files or governed target selected by the user. Use the installed executable's absolute path. The first guide uses one MCP client and one real workflow. A user with history can ask about something they actually decided and follow a source. A user starting fresh can save useful information as they work. Connecting validates setup, and a query that lacks evidence reports the gap.

## Hermes embedding setup

1. Keep the existing config picker and add an inline option to enter the OpenAI-compatible embedding URL, model, dimensions, normalization and API key. Show the current route and whether a credential is available. A user can reuse an existing compatible credential in the selected Switchboard file. Hermes supplies completion authentication through its own provider path.
2. Extend the existing authenticated Setup request and CLI prompt. Reuse the dashboard's same-origin checks, Desktop's verified native admission, the managed-profile restriction, and the profile setup lock. Submit sensitive input through the Setup request and bounded native stdin, with a masked field or terminal prompt. Exclude keys from config summaries, command arguments, browser storage, tool replies, and logs. Return the existing safe Setup status and error fields. [Existing setup route](https://github.com/Lokee86/reliquary-hermes/blob/4acabc7fb5406ce32fa51a1d40cf35d4c2626edd/docs/local-service.md#native-switchboard-embedding-route)
3. The native host uses `ReliquaryConfig::open` or `new_blank`, the existing Embedding slot and protected credential writer. Use a profile-local CVCFG for a new route, preserve other settings when editing an existing one, and keep unrelated credential references intact. Validate locally before publication. Save with Switchboard's atomic writer and update the existing `processing.json` selector only after the config is usable. For an edit to the already selected file, the atomic save is the publication boundary. On failure the previous selection is usable and a retry is safe. Existing external pointers retain their supported reuse path. [Config API](../../src/configuration.rs) · [Credential and route behavior](../configured-runtime.md)
4. Show when the saved embedding route will take effect after the normal host restart. Continue to use the existing embedding identity compatibility check for RELs that already have vectors. Surface its actionable failure if the selected route and stored identity differ. A local configuration check confirms that the route and key can be loaded. Network verification remains the explicit provider probe. [Resume or recover](../operator-workflow.md#resume-or-recover-work)

Hermes uses its existing install and bundled-host workflow for this update. The Setup change lives in the plugin.

## Standalone setup and admission

- Put `setup` and `mcp` in the existing detached CLI workspace. Reuse owner creation and CLI mount admission for plain REL/PHY 2.1 files. The launch options name one primary REL, the optional active PHY, the selected config, and any explicitly mounted parent RELs. Use existing read-only or writable owner admission and report a busy owner through the normal lease error. Creation requires a new path and explicit choice. Owner paths and access are set at launch. Tool arguments identify already admitted owners.
- Setup reuses `ReliquaryConfig` and the existing protected credential input. Model-backed recall uses General and Embedding. Processing an import through `ready` also requires the explicit Entity Resolution slot. When configuring import processing for the first time, default that slot to the chosen General model and credential and show the selection. Keep existing per-stage options, the optional Memory Context route and normal General Decision behavior. Verify readiness against the actions the user selects. Exact reads from a readable owner and direct authorized writes can operate with model routes unset. [Route selection](../configured-runtime.md#route-selection)
- A governed target uses the existing configured service discovery, target binding and standalone browser sign-in. The service resolves the registered PHY and the current access grants. Use the landed `GovernedClient` path for inspection, recall and writes. The MCP process keeps an expiring service session in memory. Its protocol startup can report a pending sign-in or a safe configuration error while a browser sign-in completes. Keep credentials and session material out of the printed client config. After expiry or revocation use the existing re-admission path. A protected file remains locked if the service or the user's admission is unavailable.

## MCP tools and source references

Run a local stdio server in `reliquary mcp`. Use a maintained MCP SDK in the detached CLI workspace and its initialization, tool discovery and tool-call handling. Stdout carries the protocol. Keep diagnostics on stderr with the existing safe error codes and operation references. Stop work and release owned mounts on client disconnect. [CLI workspace](../../cli/Cargo.toml) · [Runtime errors](../public-product-api.md#errors-and-compatibility)

List the normally available Memory Context and Ego tools at initialization. An MCP connection can span chats. A client may call any exact read first, using an exact source reference from a previous answer, inspection result, or direct lookup. Owner grants and current evidence visibility apply on each operation.

| Tool | Contract |
| --- | --- |
| `memory_context_retrieval` | Run the existing Context investigation against the primary REL, active PHY and authorized mounted parents. Return a package ID, checked content, exact references and any evidence gaps. Optional `earlier_packages` IDs seed gap-closing within the current connection. Bound retained packages and revalidate their references before reusing evidence. |
| `archive_read`, `echo_read` | Open the referenced conversation range or its linked execution evidence. Scope the exact source to its owner and check the current source cut. |
| `memory_read`, `memory_traverse` | Read the exact Memory or verified Observation revision. Traverse from an exact Memory seed using the existing bounded graph read and return owner-qualified references for eligible neighbors. |
| `create_memory` | Write supplied content as a user-origin Memory to an explicitly selected writable owner. Accept title, content, category, type and a stable request ID. Use the checked Create path and return its committed receipt. Route private writes through the active PHY's own authority and publication boundary. |
| `lookup_anchors`, `pin_anchor`, `modify_anchor`, `delete_anchor` | List or filter Pins and use the existing append-only Pin operations with explicit REL or PHY scope. Use expected revisions for edits and deletion. An empty lookup covers Mercury's `list_pins` capability. |

Reuse the source match, range, visibility and revision checks in Core's exact readers. Return structured owner-qualified references from Context, with the Memory or Observation ID and revision, or the Archive conversation and node range with offsets where applicable. Resolve each reference against the admitted owner's current history generation before read or traversal. If the source was withdrawn, revised incompatibly or is outside that admission, return the existing unavailable, stale or denied result. A reference identifies evidence and the mounted owner grant authorizes the read. [Exact evidence machinery](../../src/retrieval/memory_context/evidence.rs)

Share the existing investigation, evidence validation and response assembly between hosted turns and the MCP inspection path. Give the latter a read response that can be returned directly to the client. Use the same evidence resolver for exact references without borrowing the hosted controller's per-turn unlock or manufacturing a delivery confirmation. For protected targets, expose the inspection and exact operations through the landed service and recheck its policy at disclosure or publication. Retain the existing hosted paths for the exact tool unlock and confirmed Freshness awards. A generic MCP tool response uses inspection semantics. [Memory Context API](../public-product-api.md#memory-context-retrieval)

`create_memory` in a hosted chat retains evidence from its admitted turn. Standalone `create_memory` receives the text to save and records user-origin provenance through the checked direct Memory workflow. Assign the creation time on the first accepted write and recover that time from the original record by the existing principal-bound mutation identity when replaying, under the same writer lock. A retry with unchanged content can return the original receipt after reconnect. A changed draft with the same request ID is a conflict. If the landed Core lacks a direct user-origin PHY operation, extend that workflow through its authorized owner-session writer and governed service boundary with the same publication checks. A regular MCP connection receives tool calls. Conversation history can come from an import, explicit saves, or a client that supplies trusted completed turns through the existing host capture path. [User-origin writes](../public-product-api.md#checked-user-origin-memory-mutations) · [Hosted retention](../public-product-api.md#explicit-memory-requests)

## Reliquary release build

Use a Reliquary GitHub Actions release workflow modeled on the existing native host matrix. Build `reliquary` from `cli/Cargo.toml` with the locked dependency set and an identified Rust toolchain. Fetch locked dependencies before the offline build. Check out the exact release candidate with enough history to verify the governance landing gate before compilation. The binary contains CLI and MCP.

| Platform | Target | Verification baseline |
| --- | --- | --- |
| Windows x86-64 | `x86_64-pc-windows-msvc` | Native Windows x64 runner |
| Linux x86-64 and ARM64 | `x86_64-unknown-linux-gnu`, `aarch64-unknown-linux-gnu` | Native Ubuntu 22.04 runners for both CPUs |
| macOS Intel and Apple Silicon | `x86_64-apple-darwin`, `aarch64-apple-darwin` | Native macOS 15 runners, deployment target 15.0 |

Stage one ZIP on Windows and one compressed tar archive per Unix target. Each carries the executable, quickstart and license notices with corresponding source for the exact revision. Generate SHA-256 checksums and attest the archives. Run the installed-binary smoke from unpacked artifacts so filesystem layout, permissions and the MCP executable path are exercised. Use the same verified archives for the GitHub Release and point the README to them when available. Record tested OS floors and existing OS credential-store requirements. [Native packaging precedent](https://github.com/Lokee86/reliquary-hermes/blob/main/.github/workflows/native.yml) · [Distribution terms](../../README.md#license)

## Implementation plan

| Work | Depends on | Deliverable |
| --- | --- | --- |
| 1. Hermes Setup | Spec pause lifted | Inline dashboard form and terminal prompt, shared native config update, generated contracts and stock plugin documentation. This can proceed alongside standalone code. |
| 2. Standalone setup and Core operations | Spec pause lifted. Integrate against the landed governance contract before build. | Guided setup, fixed owner admission and reusable Context inspection, exact reads and authorized writes for both owner paths. Add the service operations needed for protected targets through its existing policy model. |
| 3. MCP and first-use guide | 2 | Local server in the CLI binary, complete tool contract, scoped source references and real-history setup instructions. Document the launch config and the tested client path. |
| 4. Standalone release build | 2–3 and governance merged into Core `main` | Focused product checks, Core release archives and evidence across the five native targets. Update CLI, public API, configured runtime and maintainer docs. |
| 5. Hermes package | 1 and verified Core source | Pin the config-capable native host and qualify the form through the normal plugin build. |

Worktree preparation, source edits and static checks can proceed under the build gate after the pause. Start binary-dependent checks and release jobs when the gate is satisfied. CLI requests, CVCFG files and existing plain owners retain their current formats. The protected format and authority remain owned by governance. The Hermes config picker stays available for existing profiles.

## Focused verification

| Check | Required evidence |
| --- | --- |
| Hermes first setup | One disposable profile creates and selects its embedding route inside Setup, reopens the host and uses it with a scripted provider. Check the existing admission denial and that an invalid update preserves the current selection. Inspect response and logs for the credential canary. Reopen an existing configured profile through the picker. |
| Standalone MCP | Start via stdio on a small imported history fixture. Discover the tools, read a known exact source before a Context request, ask a question with citations, and follow one previous package. Check a durable direct Memory save and Pin edit through their normal receipts, including retry/reopen. Verify that the reads alone produce no Freshness receipt. |
| Protected owner scope | Reuse the governance fixture on the installed MCP path. Use an authorized REL, a denied owner and the admitted private scope. Revoke access while a Context request is in flight and verify disclosure and writes use the current service fence. Verify that the protected owner opens with its service running independently of Mercury. |
| Release archives | On all five runners unpack and start the shipped binary, verify target and revision, open a disposable owner and perform an MCP initialize and tool-list exchange. On one packaged build connect a supported MCP client and complete one cited recall with scripted routes. Verify published artifact identities against the recorded checksums and build attestations. |

Use existing host, Core and governed fixtures and scripted providers. Run the repository-required build and documentation checks on affected packages. The guide uses a user's real project or existing history. Test data belongs in the disposable verification fixtures.

## Related docs

- [CLI operations](../reference/cli.md)
- [Configuration and protected credentials](../configured-runtime.md)
- [Public product API](../public-product-api.md)
- [Memory Context design](memory-context-retrieval-spec-2026-11-28.md)
- [Runtime Gateway](../architecture/gateway.md)

## Notes

Governance is tracked by the Reliquary governance and protected RELs specification in `docs/planning/reliquary-governance-spec-2026-12-02.md`. At drafting, its service and acceptance commits were on the governance integration worktree. The post-pause build check uses the merged Core revision. Remote MCP transport, Python packaging, and capture conventions for external clients are separate follow-up designs.
