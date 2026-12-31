# Configured runtime

Parent index: [Documentation](./INDEX.md)

## Purpose

This guide explains how to prepare, protect, inspect and use Reliquary's provider configuration without exposing credentials.

## Overview

The canonical local file is the existing binary `reliquary.cfg` (`CVCFG` 1.0). Root's `ReliquaryConfig` wraps Switchboard's persisted objects; `ConfiguredRuntime::from_path` validates and binds selected routes offline. Configuration supports model routes, encrypted credential objects, archive fragment policy, retrieval weights/limits and Dream inference concurrency. Unknown nonreserved objects are preserved during updates.

Hosts that own inference transports can use `ConfiguredRuntime::hosted(general, embedding, identity)` without opening or creating CVCFG. The `GeneralEndpoint` and `EmbeddingEndpoint` implementations remain host-owned; the identity records non-secret provider/model names, embedding dimensions, shared input semantics and normalization. Root validates the endpoints' reported model, dimensions and normalization against that identity. The supplied general endpoint serves ordinary general/entity-resolution semantic routes and the existing general-backed Chronos, entity-resolution and memory-retrieval decision adapter. Insomnia and Dream keep their existing general fallback, and retrieval settings and worker defaults remain Root-owned. Hosted readiness is offline; `online_probe` is the explicit synthetic provider boundary. Credential values, profile names and worker leases do not enter the processing route identity. Before first binding hosted vector metadata, a host can call the authorized read-only `Instance::has_active_vectors(owner)` summary; an existing vector set with no host identity marker must be treated as unknown provenance.

Hosts that store model selection in Switchboard can use `ConfiguredRuntime::hosted_switchboard(&HostedSwitchboardConfig, completion_resolver, embedding_resolver)`. `HostedSwitchboardConfig` persists credential-free endpoint references and optional model/reasoning labels in the Switchboard-owned `models.<slot>` CVCFG objects, while endpoint adapters, provider scopes and credentials remain owned by the host. The resolvers must bind locally without network calls and report canonical provider scope plus an endpoint whose resolved model and embedding compatibility match the selected record. This constructor applies Switchboard's dedicated decision, shared decision, then general fallback precedence. Its processing identity includes effective endpoint references and resolved provider/model, reasoning and embedding semantics, so changing a host account reference invalidates affected work even when model labels match. It preserves the earlier hosted identity only for the migrated `chat`/`chat` route shape with no processing overrides and legacy embedding normalization.

`Gateway::set_runtime(Some(&runtime))` supplies the Entity route for both initial and automatic cross-REL comparisons. A trusted caller can replace the binding or clear it with `None`. Eligible sessions can complete locally decidable work before inference becomes available. [Cross-REL Entity identity](public-product-api.md#cross-rel-entity-identity)

The same runtime binding starts Perception for authenticated `ManageRel` sessions on writable RELs. Hosts enabling Perception alone call `Gateway::set_perception_runtime` to keep Entity routing independent. Configure General, Embedding and a General Decision route for Observation Contribution and Verify. Standalone Switchboard sends the configured decision model, `state`, and `questions` to the native decisions URL. Hosted Switchboard adapts its configured General Decision completion endpoint to the checked choice contract. A host can override the Observation route with `ConfiguredRuntime::with_native_perception_decision(endpoint, route_identity)`. Perception waits when the runtime has neither decision selection. [Same-REL Observations](public-product-api.md#same-rel-observations)

Supply a stable nonsecret route identity of up to 256 bytes. The identity and the bound decision model affect only the Perception work-attempt identity. Hosts using an HTTP decisions endpoint can build the bounded transport with `ConfiguredDecisionEndpoint::native(url, model, api_key)` and pass it as an `Arc<dyn DecisionEndpoint>`. The key stays in memory in the client and belongs in the host's credential store. Offline construction validates the route. Use `online_probe_route("native-perception-decision")` to exercise this binding with synthetic input.

Hosts combining their own completion transports with a protected Switchboard embedding route can load `ResolvedEmbeddingRoute::from_path(path)` from the protected CVCFG. It returns the embedding endpoint, an endpoint-scoped provider ID and `SearchQueryDocument` semantics for `HostedInferenceIdentity`. The loader reads the explicit embedding slot and opens only its credential. Resolution is offline and returns `None` for an absent embedding slot. Requests distinguish `search_query` and `search_document`. The transport sends at most 16 inputs per request and applies the response-byte limit and 60-second deadline to the whole bounded call. [Embedding transport](architecture/switchboard.md#routing-and-state)

Hosts can load `ResolvedDecisionRoute::from_path(path)` from the same CVCFG to bind the explicit General Decision endpoint for Perception. The offline loader opens only that route's credential and returns its endpoint and stable nonsecret identity for `with_native_perception_decision`. An unset General Decision slot returns `None`.

```rust
let identity = HostedInferenceIdentity::new(
    "host-runtime", "general-model", "host-runtime", "embedding-model", 1024,
    HostedEmbeddingInputSemantics::Shared, EmbeddingNormalization::L2,
)?;
let runtime = ConfiguredRuntime::hosted(general, embedding, identity)?;
```

The public Root crate reexports the endpoint traits and errors, `HostedInferenceIdentity`, `HostedEmbeddingInputSemantics`, and `SwitchboardEmbeddingMode` for this boundary. Root's existing `EmbeddingMode` remains the vector-workflow mode.

## Create and validate configuration

`reliquary setup` can open a selected CVCFG or configure a new General and Embedding route for standalone recall. For import through `ready`, it can configure the explicit Entity Resolution slot with the selected General model and credential. The MCP launch uses the selected file and preserves the no-model mode when the path is omitted. For protected owners, the running governing service supplies its configured routes. [Standalone setup](operator-workflow.md#connect-a-standalone-mcp-client)

Prerequisites: a writable config location and a supported OS credential service. For the standard local profile, `ReliquaryConfig::new(path)` prepares product defaults and route definitions in memory; it creates no credential objects, API keys or OAuth tokens until a credential is added and saved.

```text
reliquary --config reliquary.cfg config show
reliquary --config reliquary.cfg config verify
```

If the file does not yet exist, `config show` displays the standard defaults without saving them. `config verify` opens the file and prints selected-route readiness without contacting a provider. Expected result is JSON containing `verified: true` and a readiness report. Route absence, invalid objects, missing credentials or inaccessible master key are reported as errors; they do not silently become provider success.

### Add credentials

API keys are prompted without echo. `--stdin` reads one bounded line (maximum 64 KiB); use a protected pipe, not a literal argument:

```text
reliquary --config reliquary.cfg config credential add-api-key embedding
reliquary --config reliquary.cfg config credential list
```

The first saved credential creates a random master key in the operating system credential service, bound to the canonical config path, before encrypted credential data is committed. Windows uses Credential Manager, macOS Keychain and Linux Secret Service. A copied or moved config file does not carry the key to the new canonical path. An encrypted config whose key is missing or inaccessible fails closed. `login-codex`, `refresh-codex` and `remove` manage Codex credentials; see the [CLI reference](reference/cli.md).

### Route selection

`config model set-ROUTE` stores a model route. `clear-ROUTE` removes it. Route labels are `general`, `memory-context`, `insomnia`, `insomnia-metadata`, `entity-extraction`, `general-decision`, `entity-resolution-decision`, `memory-retrieval-decision`, `entity-resolution`, `dream` and `embedding`. General and embedding routes select `openai-codex` or `openai-ready`. Decision routes use a compatible decisions URL. Configure route credential IDs to match entries in `config credential list`.

Fresh `ReliquaryConfig::new` standard model defaults are:

| Slot | Provider/model | Additional default |
| --- | --- | --- |
| General | OpenAI Codex `gpt-6-luna` | low reasoning; credential ID `codex-alt` |
| Insomnia | OpenAI Codex `gpt-6.2-sol` | low reasoning; `codex` |
| Insomnia metadata | OpenAI Codex `gpt-6-luna` | low reasoning; `codex` |
| Entity extraction | OpenAI Codex `gpt-6.2-sol` | low reasoning; `codex-alt` |
| Entity resolution | OpenAI Codex `gpt-6.2-sol` | low reasoning; `codex-alt` |
| Dream | OpenAI Codex `gpt-6-luna` | low reasoning; `codex-alt` |
| Entity-resolution decision | OpenAI-compatible `typesafe/jev-1.16` | OpenRouter decisions URL; `embedding` |
| Embedding | OpenAI-compatible `qwen/qwen3-embedding-8b` | OpenRouter embeddings URL; 1024 dimensions; L2; `embedding` |

The standard profile does not create credentials for those IDs. Existing profiles are never rewritten by this default refresh. `config show` includes `model_advisories` for explicitly configured older Codex model IDs and the older standard Entity Resolution Decision model, naming the suggested replacement and route update command. This is an offline recommendation, not a claim that a particular account can use the replacement. Use `config verify --online --route LABEL` to test an explicit model route with synthetic content. Failed provider probes identify the configured model and route when available; changing an unavailable model requires an explicit `config model set-ROUTE` with the selected model, credential ID and other required settings. Preserve deliberate model overrides, absent decision routes, and the accepted embedding profile. Switchboard selects routes as follows:

| Consumer | Route selection |
| --- | --- |
| Insomnia | `models.insomnia`, then General |
| Insomnia ownership metadata | `models.insomnia_metadata`, then selected Insomnia route, then General |
| Dream | `models.dream`, then General |
| Context Agent | `models.memory_context`, then General |
| Entity generative resolution | explicit `models.entity_resolution` only; otherwise unavailable |
| Chronos decision | General Decision, then adapted General, then unavailable |
| Entity-resolution decision | dedicated route, then General Decision, then adapted General, then unavailable |
| Memory-retrieval decision | dedicated route, then General Decision, then adapted General, then unavailable |
| Observation contribution and Verify | explicit hosted decision override, then configured General Decision, then unavailable |
| Embedding | explicit compatible Embedding route only |

Entity Extraction uses its configured general route to extract exact mention spans from accepted Memory bodies. When the route is absent, the processor uses the configured Insomnia or general endpoint with the same extraction prompt. Entity Resolution uses its own route after Dream. A selected route's provider failure is reported directly.

## Runtime policies

Start with `reliquary config describe`. For an existing profile, run `reliquary --config FILE config show --effective`. Add `--owner ID` for a specific REL or PHY. The report separates the stored fragment and Dream values from the settings in use. Existing profiles keep their previous execution defaults, including eight fixed Dream workers even when the stored concurrency is 12. Stored `archive.fragments` alone never changes a published search generation.

A preset is a complete replacement for the previous policy. Omitted fields inherit from the profile or product defaults. Set `format_version` to 1. Use lowercase 32-digit hexadecimal owner IDs from the admitted files. A path or display name cannot identify an owner. This example lowers the Dream limit on one owner, keeps other owners at four workers and customizes only that owner's verifier.

```json
{
  "format_version": 1,
  "limits": {"inference_in_flight": 6, "background_in_flight": 4, "models": {"example-model": 3}},
  "systems": {"dream": {"workers": 4}, "insomnia": {"workers": 2}, "ego": {"mode": "off"}},
  "routes": {"verifier": "general"},
  "contracts": [{
    "operation": "dream.verify",
    "id": "checked-links",
    "revision": 2,
    "extends": "builtin/dream.verify@v1",
    "instructions_append": "Use uncertain when the excerpts do not resolve a question.",
    "response_fields": {
      "relation_supported": "relation_supported",
      "direction_supported": "direction_supported",
      "evidence_supported": "quotes_support_proposal"
    }
  }],
  "owners": {
    "01010101010101010101010101010101": {
      "systems": {"dream": {"workers": 2}},
      "operations": {"dream.verify": {"route": "verifier", "contract": "checked-links@2"}}
    }
  }
}
```

Save as `policy.json`, replace the example ID and model, and configure the General route first. A preview resolves routes locally and reports the digest to use for apply. [Command examples](reference/cli.md#runtime-policy-commands) cover conditional updates, rollback and synthetic contract checks.

### Execution controls

| Setting | Effect |
| --- | --- |
| `systems.<name>.mode` | `automatic` admits configured work. `manual` requires a manual runtime view. `off` blocks that system even in a manual view. Owner overrides apply after profile settings. Existing grants, pause, route and source requirements still apply. |
| `systems.dream` | `workers` 1–8, `pool_size` 1–128, `candidates_per_source` 1–12 and `maintenance_interval_ms` 250–86400000. Quotas affect new captures. Existing captures keep their ordered work. |
| `systems.insomnia` | `workers` 1–8, `max_episodes` 1–1024 per drain and `lease_duration_ms` 1000–86400000. The caller can request fewer Episodes. Concurrent claims use separate worker IDs. |
| `systems.entity_extraction` / `systems.entity_resolution` | `workers` 1–16 (default 1). Profile and owner settings select the smaller limit for a REL with a routed PHY. Each worker performs independent calls, subject to shared model, total and background admission limits. |
| `limits` | Share `inference_in_flight`, `background_in_flight`, per-model `models`, `wait_timeout_ms` and `max_requests` across one bound runtime and its clones. Default wait is 60 seconds. The request budget counts admitted endpoint calls, including failures. |
| `archive` | `turns` 1–1024, `overlap` 0 to turns minus one, `passage_bytes` 256–12000. Defaults are 8, 2 and 12000. Run Archive publication after editing. Source turns remain intact. |
| `retrieval` | Override `candidate_limit`, `result_limit`, `lexical_weight` and `semantic_weight`. Inherit unspecified fields from existing retrieval settings. Existing request validation and caller result caps remain in force. |

Entity Resolution can use an explicitly configured dedicated Entity Decision route, or the explicit shared Decision route if no dedicated route is available. Without an explicit Decision route it uses only the configured General Entity evaluator. Incomplete or ambiguous decisions fall back to that General evaluator when configured; a provider throttle or unavailable route does not grant permission to bypass stage admission.

Configured processing gates Insomnia, Dream, entity extraction and resolution, vector building and Archive publication. Identity controls cross-REL entity comparison. Perception and Ego control their workers. Retrieval and Memory Context gate configured reads and investigation. Disabled stages can leave imports pending. A required stage with no usable endpoint can return unavailable. A processing invocation can admit its other automatic stages too. Relationships has no automatic proposer. With a runtime installed on the Gateway or governing service, `relationships.off` blocks new management-created Relationships. Existing grants still apply. Retirement and historical inspection stay available. Policy does not withdraw source access, disable maintenance needed for consistency or erase existing results.

### Operation contracts

`config contract list` lists operation IDs and their bindings. Use `config contract fork` to pin a built-in revision. Customize `instructions`, `instructions_append`, `examples` and an optional complete one-to-one `response_fields` mapping from canonical to provider names. Core maps replies back before domain validation. The verifier still requires independent relation, direction and evidence checks. Choose a new ID or increment the revision when editing an activated contract. A schema-dependent mapping is checked against the actual request before dispatch. Use a synthetic test first.

Completion operations support `route`, `contract`, `max_input_bytes`, `max_output_bytes`, `max_output_tokens`, `temperature` and `timeout_ms`. An alias resolves once to `general`, `dream`, `insomnia`, `insomnia-metadata`, `entity-extraction`, `entity-resolution` or `memory-context`. Unsupported transport controls fail binding. Decision operations accept instruction edits and byte limits while preserving the consumer's question IDs, choices and answer schema. Query and document embedding operations accept input byte limits. Changing embedding semantics requires a compatible profile. Operation overrides require a usable underlying route.

### Activation and recovery

`config apply` saves a new immutable revision. Rebind the runtime or restart the host to activate it. The first write of `runtime.policy` changes the CVCFG header to 1.1. Older readers reject the file. Back up the original profile and check every reader before upgrading. Revision zero is the original empty policy. Rollback appends a revision and keeps the 1.1 header and history. A policy-bearing file with protected credentials authenticates the policy and the three settings objects alongside the model routes. Credential-free presets have no signature. Treat preset files and contract instructions as trusted local configuration. Keep secrets and private examples out of them.

Preview, effective inspection and synthetic tests do not contact providers or migrate key material. Apply requires a matching revision, policy digest and request ID. Retry the same request unchanged after a lost response. A conflicting file edit requires reopening and previewing again. Existing object and file size limits apply to the full history.

Fixed Dream stores separate classifier and verifier bindings. An unfinished verification can use a revised verifier against a matching saved classification. Incompatible completed attempts remain held. Restore the matching settings before resuming those attempts. Changing worker counts alone preserves reuse.

### Scope of this release

Quotas are per bound runtime. An independent binding starts new counters. Hosts can call `replace_policy` on a policy-bound runtime to invalidate queued work and reject answers still in flight while retaining usage across clones. Install the returned runtime for subsequent work. A file edit alone cannot interrupt a running host. A tool conversation or provider-internal batch can make multiple transport requests per admission. Explicit online probes use their own route checks. There is no durable cost ledger, cross-process scheduler, automatic hot reload or selective history reprocessing command. See [remaining work](planning/runtime-configuration-plan-2026-12-13.md#implementation-status).

## Product settings and CVCFG contract

Root retains three binary settings objects. Update those through `ReliquaryConfig` setters and `save()`. New [runtime policies](#runtime-policies) use a separate revisioned object in the same CVCFG file.

| Product object | Fields in payload order | Default | Validation |
| --- | --- | --- | --- |
| `archive.fragments` | `turns`, `overlap` (`u64` little-endian each) | 8 turns, 2 overlap | `turns` must be positive and `overlap < turns`; otherwise the object is invalid. |
| `retrieval.default` | candidate limit, result limit (`u64` LE), lexical weight, semantic weight (`f64` bit patterns encoded as `u64` LE) | 30 candidates, 10 results, weights 0.45 and 0.55 | Both limits must be positive, results cannot exceed candidates, candidates cannot exceed 1000, and both weights and their sum must be positive and finite. Accepted weights are normalized when used. |
| `runtime.default` | Dream inference concurrency (`u64` LE) | 12 | Must be positive and representable as the platform's `usize`. |

The public Root settings types and methods are `FragmentConfig` / `set_fragments`, `RetrievalConfig` / `set_retrieval`, and `RuntimeSettings` / `set_runtime_settings`. A setter validates before storing its value in the in-memory configuration and returns `ConfiguredRuntimeError::Invalid` with the corresponding object name for invalid settings. `open()` applies the same validation to stored objects; a wrong schema, nonzero flags, wrong payload length, invalid field values, or an integer that cannot fit `usize` rejects that object as `invalid product configuration object`.

`ReliquaryConfig::new(path)` creates the standard model-route profile plus these product defaults in memory; it does not create credentials or write a file. `new_blank(path)` creates the same product defaults without installing model routes. `open(path)` reads an existing file and uses product defaults when any of these product objects are absent; malformed present objects fail to open. Setters and route edits remain in memory until `save()`. Saving first validates route binding, so standard routes that reference credentials not yet present fail with a credential error and are not written. Add credentials or configure routes, then save. `validate()` also validates route binding without saving or contacting a provider.

Example for a blank config with no model routes:

```rust
let mut config = ReliquaryConfig::new_blank("reliquary.cfg");
config.set_fragments(FragmentConfig { turns: 8, overlap: 2 })?;
config.set_retrieval(RetrievalConfig {
    candidate_limit: 30,
    result_limit: 10,
    lexical_weight: 0.45,
    semantic_weight: 0.55,
})?;
config.set_runtime_settings(RuntimeSettings {
    dream_inference_concurrency: 12,
})?;
config.validate()?;
config.save()?;
```

CVCFG 1.0 begins with the 12-byte header `CVCFG\0\r\n\x01\x00\x00\x00`, followed by a little-endian `u32` object count. Each entry contains a little-endian `u16` key length, `u16` schema, `u32` flags, `u32` payload length, four reserved zero bytes, then the UTF-8 key and payload. The reader rejects files over 32 MiB, more than 4096 objects, payloads over 16 MiB, duplicate keys, nonzero reserved bytes, malformed/truncated entries, and trailing data. Unknown nonreserved objects are preserved during updates. These limits and framing apply to the whole CVCFG document; encrypted credentials remain Switchboard-owned objects.

The Context Agent uses the Memory Context completion route for investigation and the final package. General serves those calls when Memory Context is unset. The Query Agent and availability hint use the Memory Retrieval Decision route for candidate selection. Hybrid Archive lookup uses the Embedding route when a compatible Archive generation is available. Exact follow-ups and confirmation use the admitted owner projection and the receiving host's delivery status. [Memory context retrieval](public-product-api.md#memory-context-retrieval)

For a standalone Memory Retrieval Decision route backed by OpenRouter Jev, Switchboard sends one typed approval choice per offered candidate in a single request. It checks every answer and returns only the identities of approved candidates from that batch. Free-text query refinement uses the configured General completion route. Initial Memory search and filtered graph traversal can use Jev with the Decision route alone. [Jev decision adapter](../crates/reliquary-switchboard/src/configured/jev_retrieval.rs)

A standalone evaluation host can use `configured_runtime_without_completion_limits` to bind the local configuration with provider transport deadlines and the General completion response-size cap disabled. Explicit caller limits and validation of typed embedding and decision responses still apply.

Switchboard's configured General endpoint can report provider token counts to an observer on an individual text or required-tool completion. The observer receives one receipt per provider request, including continuation turns and failed requests. Separate requests made inside a tool callback retain their own accounting. Receipts distinguish provider-reported input and output counts from missing usage and include the HTTP status on provider rejection.

## Security and persisted state

Credential values are encrypted in the config and redacted from readiness/inventory reports. The master key is held by the OS credential service, not a sibling plaintext file. When saving credentials or routes for a credential-bearing config, Switchboard authenticates all `models.*` route objects under a master-key-derived HMAC (`models._auth`) and binds newly encrypted credentials to require that route authentication on open so local route tampering or authenticator stripping fails closed. The service record is keyed by config path. A legacy companion `<config-stem>.master-key.json` may be imported only by the guarded migration path: Switchboard authenticates existing ciphertext, imports and rereads the key, authenticates again, and deletes the companion only after successful verification. Failed migration keeps the companion for retry and returns an error. The CVCFG file and ciphertext are not rewritten by this key migration.

`config verify --online` is the explicit provider boundary. It sends synthetic probe inputs through configured routes; `--route LABEL` narrows the probe to one route and requires `--online`. Never use real corpus data for a route probe. `ConfiguredRuntime::probe_embedding_profile` also makes bounded synthetic compatibility probes and should be treated as online work.

## Failure and recovery

- Missing/inaccessible OS key: restore the key through the OS credential service or use the original config path; do not discard encrypted credential objects. Legacy migration failures leave the companion available for retry.
- Missing referenced credential: add/authenticate the credential ID or edit the route to an available credential, then rerun offline `config verify`.
- Invalid route or product object: correct it using `config model` or a known-good config backup; keep the original before edits.
- Provider unavailable: distinguish offline readiness from an online probe failure; inspect the reported route category and retry only after correcting its configured endpoint or credential.

### Insomnia wording repair

When a parsed wording reply is malformed, disagrees with the retained ledger, or has no candidates that pass source-grounding validation, Insomnia makes at most one wording-only repair call. External all-or-nothing preparation also opts into one repair of mixed accepted and rejected groups. It preserves the accepted ledger and ownership, uses the same route and response contract, and does not send the rejected reply back. The repair must pass the same local validation. Transport failures do not trigger a wording repair; normal retry policy still applies. A reply with all candidates rejected is not treated as successful empty extraction. Intentionally omitted ledger entries still produce no memory.

Validation diagnostics distinguish an extraction error from a completed extraction with all candidates rejected. Diagnostic reasons are allowlisted and never contain raw model replies, quoted archive text, or episode identifiers.

A configured worker can record the missing route or projected provider failure in its native profile log. The route binding remains governed by configured selection and owner admission. [Runtime diagnostics](operator-workflow.md#read-runtime-diagnostics)

## Related docs

- [CLI reference](reference/cli.md)
- [Operator workflow](operator-workflow.md)
- [Switchboard architecture](architecture/switchboard.md)
- Planned configuration controls and editable inference contracts — [specification](planning/runtime-configuration-spec-2026-12-13.md) · [implementation plan](planning/runtime-configuration-plan-2026-12-13.md)
- [Configuration restoration evidence](switchboard-configuration-restoration-spec-2026-11-08.md)
- [OS master-key storage evidence](os-master-key-store-spec-2026-11-08.md)

## Notes

Root defaults and product-object validation are in [src/configuration.rs](../src/configuration.rs); fragment and retrieval limits are defined in [archive fragment](../crates/reliquary-archive/src/fragment.rs) and [retrieval policy](../crates/reliquary-retrieval/src/lib.rs). Persisted framing is in [Switchboard's config document](../crates/reliquary-switchboard/src/config_document.rs), while route binding, credential encryption and key migration live in [Switchboard protected configuration](../crates/reliquary-switchboard/src/protected_config.rs). `ConfigObject` is a Switchboard implementation type and is not exported as a Root configuration API. Historical OC02 records and disposable-copy checks are evidence, not current provider availability claims.

### Outbound inference redaction

The versioned runtime policy supports optional `redaction` at the profile (all systems) and individual `systems.<system>.redaction` levels. A system object replaces the inherited redaction object for that system. Privacy settings are profile/system scoped rather than owner overrides because a model request can combine source and destination owner evidence. The existing system names, including Entity Extraction, Entity Resolution (including its Decision fast path), Insomnia, Dream, Identity, Perception, Ego, retrieval, Memory Context, vectors and Archive, are used; the Decision consumer selects the system rather than the shared model slot.

Example policy (merge into the existing preset; do not replace unrelated route settings):

```json
{
  "format_version": 1,
  "redaction": {
    "credentials": true,
    "pii": true,
    "include_providers": [],
    "exclude_providers": ["localhost", "127.0.0.1"]
  },
  "systems": {
    "vectors": {
      "redaction": {
        "credentials": true,
        "pii": false,
        "include_providers": ["api.example.test"],
        "exclude_providers": []
      }
    }
  }
}
```

The filter names are canonical lowercase recipient hostnames without a trailing DNS root dot, not model names or credential IDs. An empty include list includes all providers; for known direct recipients, exclusion wins. A `provider_overrides` object maps exact hostnames to optional `credentials` and `pii` flags, inheriting missing flags from the enclosing policy. Provider overrides apply after the include/exclude filters, including within each system. Unknown recipients use the union of all potentially applicable protection categories. Unknown hosted recipients are treated conservatively. OpenRouter can select an unknown downstream recipient and receives the input first; enabled protection therefore applies before handing the request to it. A provider rejection is not a trigger to change provider, relax policy, or disguise the request.

The detectors reuse Archive's credential and PII heuristics. General and Decision calls sanitize nested JSON, exact repeated values, and tool results. Request-local opaque aliases preserve original UTF-8 byte offsets; local restoration of exact aliases happens before evidence validation. Original source text, REL/PHY records, citations, candidate IDs and credential headers are not changed. Ambiguous very short private values and typed numeric private fields fail closed instead of being transmitted or silently changing their type. Detection is heuristic, not a guarantee that all personal information has been found.

Archive vectors keep the legacy credentials+PII protection when no policy is specified; additional systems retain their prior unredacted behavior unless enabled. Explicit Archive policy is applied to whole original turns before fragment clipping, and its query policy matches the same document policy. Memory-vector input uses the vectors policy. The combined input policy is recorded in the embedding compatibility profile; legacy versions 2/3 remain compatible, newly redacted profiles require the same relevant input-policy flags for the selected Archive or Memory vector scope. Provider requests replace detected sensitive values wherever they recur within the same embedding batch; unlabeled secrets without any detectable context cannot be guaranteed to be identified. A different redaction policy must not reuse old vectors silently. Rebuild the appropriate vector generation explicitly if changing embedding privacy settings. Changing general/Decision redaction does not itself change existing vectors.

Inspect the resolved per-system policy using the existing effective policy command. No provider requests are required to validate or preview configuration.
