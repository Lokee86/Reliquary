# Switchboard

Parent index: [Reliquary architecture](./INDEX.md)

## Purpose

Explain the owner of runtime configuration, protected provider credentials, route selection, and model endpoint adapters.

## Overview

`reliquary-switchboard` owns configuration documents and Switchboard-reserved model objects, credential lifecycle, configured route resolution, and adapters for general, decision, and embedding endpoints. Product-owned configuration objects can coexist in the document, but Switchboard-reserved keys remain Switchboard-owned. Consumers receive endpoint traits or configured routes; semantic services do not read credential files or select their own provider implementation.

Switchboard does not own product workflows, semantic acceptance criteria, durable REL/PHY state, Gateway authorization, or the external host lifecycle. Application and semantic owners decide what operation to perform; Switchboard resolves which configured endpoint can perform it.

## Routing and state

Configuration is opened from the configured path, parsed into typed objects, and resolved into routes. Chronos, Entity resolution and Memory retrieval prefer a consumer-specific decision route, then the shared decision route, then the general route. Observation contribution and verification require a configured decision endpoint. A hosted native override takes precedence over General Decision, and route identity includes the selected model. An unavailable route leaves Observation work pending. Memory Context has a completion slot with General as its fallback. Runtime probes verify configured endpoints before consumers rely on them, and callers receive typed configuration, endpoint, status, and backpressure failures.

Root also exposes a hosted construction path for host-owned general and embedding transports. It binds the general endpoint to the ordinary general and entity-resolution semantic slots and adapts it through the existing `GeneralDecisionEndpoint` for Chronos, Entity resolution and Memory retrieval. The accompanying stable identity includes provider/model names and embedding dimensions, input semantics and normalization; it excludes credentials, profiles and leases. The path does not read persisted configuration, and Root validates reported model/dimension/normalization values before exposing the runtime.

For hosts that use Switchboard's route selection while retaining host-owned transports, `HostedSwitchboardConfig` stores credential-free endpoint references in typed `models.<slot>` objects. `ConfiguredRuntime::hosted_switchboard` resolves these references through caller-supplied, side-effect-free adapters, then applies the same decision fallback selector as standalone configuration. Hosted route objects use their own schema and cannot contain Switchboard credentials; opening a file with credential objects or standalone route records fails clearly. Saving merges pending hosted edits under the existing path lock, preserves unrelated objects, and atomically replaces the CVCFG document. Processing identity includes effective endpoint references and resolved adapter identity; the migration-compatible legacy hash is limited to the prior `chat`/`chat` hosted route shape without processing overrides.

A host can resolve a standalone protected embedding slot independently of completion. Switchboard opens the selected credential and supplies endpoint-scoped provider identity and query/document semantics for a hosted binding. See the [configuration reference](../configured-runtime.md).

The configured embedding transport splits each logical batch into provider requests of at most 16 inputs and returns the vectors in input order. Bounded calls share one response-byte budget across the requests. The whole call shares a 60-second deadline.

A cross-REL Entity receipt binds the selected Entity route by a digest of its provider, model, endpoint URL and reasoning effort. A hosted runtime binds the host's general provider and model. Changing an unrelated embedding route leaves the Entity comparison eligible for reuse.

A General tool session can announce a different set of functions with each request. Switchboard accepts calls from the current set, enforces default or host-configured turn and request-byte bounds, ignores Codex commentary messages when dispatching tool calls or parsing the terminal structured response, and lets the host confirm receipt of a prepared result before dispatching the next call. The host owns the same-turn authorization checks and the result journal.

When the standalone Memory Retrieval Decision route selects Jev, Switchboard maps the candidate approval request to typed choices and preserves the exact offered identities. The configured General endpoint handles the free-text refinement rewrite. Application retains ownership of candidate ranking and validation of approved identities. [Configured runtime](../configured-runtime.md#product-settings-and-cvcfg-contract)

Perception binds the configured general, native decision and embedding choices to each work attempt. Its receptor vectors use an independent embedding route identity. The Contribution and Verify consumers share a native transport. Hosted runtimes add that transport and its nonsecret identity with `with_native_perception_decision`. Saved hosted route references retain their existing schema and fallback behavior. Perception owns both versioned question templates and their acceptance rules. [Perception semantics](semantic-processing.md#observation-inference)

Credentials and their protected configuration are managed by Switchboard's protected-config boundary. Secret-bearing credential values are redacted from Debug output and protected key lifecycle is isolated from ordinary route data. Credentials are mutable configuration state, not part of REL/PHY owner files. Do not log or expose secrets through product objects, errors, or diagnostics.

The governance service shares Switchboard's native platform credential backend. Profile wrapping keys have a separate credential namespace keyed by profile and wrapping generation. The service owns provision, rotation and recovery. [Protected REL key custody](storage.md#protected-rel-key-custody)

## Failure and recovery

For HTTP 403, the transport returns a typed provider rejection rather than arbitrary provider strings. It recognizes only fixed error-code fields in an existing deadline-bounded response (at most 16 KiB); an unbounded transport does not add an unbounded diagnostics read and reports body_unavailable. Only recognized opaque request identifiers contribute a SHA-256-derived correlation reference. Never emit raw response bodies, identifiers, or infer a policy cause from HTTP status alone.


Invalid/reserved keys, missing route adapters, failed authentication/device flow, endpoint status failures, invalid responses, and backpressure are explicit errors. Failure to resolve the configured adapter does not silently substitute an unrelated provider. Configuration reopening reconstructs typed route and credential state; a missing protected key or invalid credential state must be surfaced as an error rather than repaired by an endpoint consumer.

The configured General route supports one named local tool in a bounded structured continuation. It validates the tool name and unique call ID, refuses parallel calls, checks the request limit on each turn and returns the terminal structured response. Application supplies the tokenizer callback and result limit for PHY compression. [General transport](../../crates/reliquary-switchboard/src/transport.rs) · [Loopback tests](../../crates/reliquary-switchboard/src/tests.rs)

Switchboard projects completion, decision and embedding errors into `RuntimeEndpointFailure`. The projection carries typed configuration, transport, provider status, backpressure and response validation facts. Backpressure retains a typed retry delay when supplied. [Safe failure projection](../../crates/reliquary-switchboard/src/configured.rs)

The bounded Codex event-stream reader limits total SSE wire bytes independently of ordinary JSON response bodies. SSE streams may include reasoning deltas, event metadata or repeated snapshots before the terminal JSON result. The existing 64 MiB wire limit applies to bounded SSE, while non-stream JSON retains its 1 MiB limit and response validation remains unchanged.

## Code map and tests

- Configuration and route policy: [`crates/reliquary-switchboard/src/lib.rs`](../../crates/reliquary-switchboard/src/lib.rs), [`model_config.rs`](../../crates/reliquary-switchboard/src/model_config.rs), [`configured.rs`](../../crates/reliquary-switchboard/src/configured.rs), and [`routes.rs`](../../crates/reliquary-switchboard/src/protected_config/routes.rs).
- Credential protection/lifecycle and transports: [`protected_config.rs`](../../crates/reliquary-switchboard/src/protected_config.rs), [`credentials.rs`](../../crates/reliquary-switchboard/src/protected_config/credentials.rs), [`key_lifecycle.rs`](../../crates/reliquary-switchboard/src/protected_config/key_lifecycle.rs), and [`transport.rs`](../../crates/reliquary-switchboard/src/transport.rs).
- Focused tests are in [`crates/reliquary-switchboard/src/tests.rs`](../../crates/reliquary-switchboard/src/tests.rs), [`configured_tests.rs`](../../crates/reliquary-switchboard/src/configured_tests.rs), [`protected_config/tests/master_keys.rs`](../../crates/reliquary-switchboard/src/protected_config/tests/master_keys.rs), and [`protected_config/tests/specialty.rs`](../../crates/reliquary-switchboard/src/protected_config/tests/specialty.rs). They cover route precedence, secret handling, protected-key lifecycle, config round trips, endpoint validation, and capability-specific adapters.

## Extension seams

Introduce a new credential kind or route slot in Switchboard, with typed validation and lifecycle tests. Keep semantic intent and fallback policy for a product operation with its Application/semantic owner; keep durable product data in owner stores; keep host credentials and host lifecycle outside this crate.

## Versioned policy binding

[ConfigDocument](../../crates/reliquary-switchboard/src/config_document.rs) requires a matching 1.1 header and policy object. [Protected configuration](../../crates/reliquary-switchboard/src/protected_config.rs) compares the original document digest under the writer lock before replacement. When protected credentials exist the route authenticator also covers policy history and legacy settings. Root owns [policy resolution](../../src/configuration/policy.rs). Switchboard exposes optional endpoint configuration and owner selection hooks with legacy defaults.

## Related docs

- [Reliquary source and binary distribution terms](../../README.md#license)
- [System architecture](system.md)
- [Semantic processing](semantic-processing.md)
- [Gateway and host lifecycle](gateway.md)

## Notes

This page describes current implementation ownership. It does not establish that any particular provider is configured or available in a deployment.
