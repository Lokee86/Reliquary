# Profile governance

Parent index: [Reliquary architecture](./INDEX.md)

## Purpose

Define the Rust contract shared by a trusted Teams host and Reliquary for profile policy, identity bindings, scoped administration and operation authorization.

## Overview

[`reliquary-governance`](../../crates/reliquary-governance/src/lib.rs) can be built and embedded independently of the memory engine. A trusted local profile directory holds one versioned SQLite catalog per profile. Both trusted processes open that same database with the expected profile ID. Profile, member, role, scope and request identifiers are typed UUIDs. Registered REL and PHY identifiers use the existing owner identity bytes with distinct Rust types.

The catalog persists the current policy and monotonic revision as one versioned record. Each accepted save appends an audit receipt in the same durable transaction. Audit receipts identify the actor, action, affected scopes and IDs. The receipt index stores a digest to recognize exact retries. Login tokens, owner file content and transcripts stay outside the catalog.

## Identity and owner binding

A trusted caller first verifies the OAuth proof and its audience or exchange binding, then constructs `VerifiedIdentity` from its verified issuer and subject. The catalog matches the pair exactly against a configured issuer and a current member binding. A profile owner can link an independently verified alternate identity to the same member. Relating two accounts by email or a supplied subject alone grants no access.

Use `resolve_teams_identity` for verified Teams login and `resolve_identity` for independent login. Each accepts an explicit PHY ID or admits a session without a PHY. The corresponding registered-identity helpers require and select the member's current PHY. Changing a registration invalidates earlier sessions for that member. A PHY is registered to at most one member per profile. Other profiles manage their own registrations for the same owner ID. The trusted caller verifies ownership before registering either file type.

A Teams-derived membership depends on Teams admission regardless of which OAuth path the member uses. Disabling Teams also withdraws sessions admitted through Teams for standalone members. Independent sessions of standalone members continue. Enabling Teams again requires a new admission for affected sessions. Full member revocation retires the membership, withdraws assignments and delegations, and reserves its linked identities. A separately authenticated owner-local recovery session can update policy and registrations.

## Roles and scopes

A role defines a tier, permissions and its available scopes. An assignment grants that role to a member in exactly one of those scopes. Assignments compose across explicit scopes. The profile owner's scoped actions also require assignments. Teams evaluates scope operations without a PHY. A REL request additionally requires the active registered PHY and an explicit link between the requested scope and the registered REL ID. A private PHY request must match the session's registered PHY. The caller applies existing source, owner-session and workflow checks to the authorized operation.

`Access` grants Mercury session view and use and a source-bound turn capture. With the default read policy it also grants REL browse, recall, exact Memory reads, Archive search and source reads, Echo evidence, Pins and summary reads. Enabling finer reads requires the individual REL read permissions. Arbitrary capture staging, Memory edits, pruning, processing and maintenance have separate grants. Owners can inspect full policy and audit history. Delegated administrators can inspect policy for their assigned scopes and receive a scope-projected role view.

Creating, editing and assigning roles require separate administrative permissions. Each delegated action also needs an owner-configured limit in every affected scope. Managed role tiers must be strictly below both the limit and the role through which the actor exercises the administrative permission. A permission limit can authorize grants the delegate cannot personally use. A role allowlist permits assigning, revoking, retiring or narrowing existing listed roles. It cannot add grants to those roles. A delegate cannot edit any role they hold or change their own assignments or effective access. The catalog checks the ordered batch and the resulting references before commit. Retiring a role withdraws all its assignments in the same revision.

## Saving policy and fencing effects

Use `PolicyCatalog::apply` with the actor, expected revision, request ID and typed changes. Every accepted batch advances the revision once. Conflicting request IDs and stale saves fail without changing policy. A retry with its original request and a currently authorized actor returns the original receipt. Revoked actors cannot replay a receipt. The local owner can read receipts in revision order.

Admission uses `authorize` to check all required resources against one revision. `with_authorized_publication` rechecks the complete request while holding the same SQLite immediate transaction reservation used by policy saves, including across local processes. Its synchronous callback receives the current revision and performs the final durable write or queues the authorized disclosure before releasing the fence. Compare the captured admission revision in the callback when a capability requires an exact revision. Acquire owner or outbox locks before the profile fence. Complete model calls, network work and preparation before entering it. Callbacks must avoid catalog reentry and deferred publication. A busy or unreadable catalog prevents authorization.

## Related docs

- [Gateway and host lifecycle](gateway.md)
- [Owner sessions](owner-session.md)
- [Governance and protected REL specification](../planning/reliquary-governance-spec-2026-12-02.md)
- [Behavioral contracts](../development/behavioral-contracts.md)

## Notes

Use a protected service-account directory on a local filesystem with working SQLite locking. The package tests use synthetic login claims and disposable databases, including an interprocess revocation fixture. The login transport, protected storage and product-level gates belong to the respective service and owner components.
