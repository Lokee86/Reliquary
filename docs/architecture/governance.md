# Profile governance

Parent index: [Reliquary architecture](./INDEX.md)

## Purpose

Define the Rust contract shared by a trusted Teams host and Reliquary for profile policy, identity bindings, scoped administration and operation authorization.

## Overview

[`reliquary-governance`](../../crates/reliquary-governance/src/lib.rs) can be built and embedded independently of the memory engine. A trusted local profile directory holds one versioned SQLite catalog per profile. Both trusted processes open that same database with the expected profile ID. Profile, member, role, scope and request identifiers are typed UUIDs. Registered REL and PHY identifiers use the existing owner identity bytes with distinct Rust types.

The catalog persists the current policy and monotonic revision as one versioned record. Each accepted save appends an audit receipt and its scope index in the same durable transaction. Audit receipts identify the actor, action, affected scopes and IDs. The receipt index stores a digest to recognize exact retries. Login tokens, owner file content and transcripts stay outside the catalog. `profile_at` discovers the ID at a path selected by trusted local configuration. Opening the catalog for a configured owner still checks the expected profile.

## Identity and owner binding

A trusted caller first verifies the OAuth proof and its audience or exchange binding, then constructs `VerifiedIdentity` from its verified issuer and subject. The catalog matches the pair exactly against a configured issuer and a current member binding. A profile owner can link an independently verified alternate identity to the same member. Relating two accounts by email or a supplied subject alone grants no access.

Use `resolve_teams_identity` for verified Teams login and `resolve_identity` for independent login. Each accepts an explicit PHY ID or admits a session without a PHY. The corresponding registered-identity helpers require and select the member's current PHY. Changing a registration invalidates earlier sessions for that member. A PHY is registered to at most one member per profile. Other profiles manage their own registrations for the same owner ID. The trusted caller verifies ownership before registering either file type.

A Teams-derived membership depends on Teams admission regardless of which OAuth path the member uses. Disabling Teams also withdraws sessions admitted through Teams for standalone members. Independent sessions of standalone members continue. Enabling Teams again requires a new admission for affected sessions. Full member revocation retires the membership, withdraws assignments and delegations, and reserves its linked identities. A separately authenticated owner-local recovery session can update policy and registrations.

### Standalone sign-in

The profile service uses a configured Google OAuth Desktop client. The desktop client binds a temporary loopback listener, requests a sign-in for its callback URL, and opens the returned authorization URL in the system browser. The sign-in binds the callback to a short-lived one-use request, random state and nonce, and an S256 PKCE verifier held by the service. The desktop client returns the authorization code and state to the service to complete the exchange.

The service exchanges the code at the fixed Google token endpoint and verifies the signed identity token using Google's HTTPS signing keys. It requires the configured Desktop client audience, the canonical issuer `https://accounts.google.com`, a valid token lifetime, and the original nonce. Only this verified issuer and subject reach the catalog. The same issuer and subject resolve to the same member and PHY through the hosted and standalone paths.

### Local service transport

The profile service listens on a local Windows named pipe or a Unix socket derived from a configured profile directory and ID. Windows restricts the pipe to the owning account and rejects network clients. Both ends check the peer's account, elevation and Windows session. Unix requires a private profile directory and checks both peers' effective user ID.

Each connection exchanges one length-prefixed JSON request and response, with a 1 MiB limit per frame. The service checks login and operation grants independently of the operating-system peer check.

### Governed memory context

An attested model host starts a Context turn for the target scope and active registered PHY. The service mounts the primary REL and its separately authorized parents and admits the source permissions used by the investigation. When finer reads are enabled, Context requires the Memory, Archive, Echo, Graph browsing and recall grants needed by its lookup tools. Ordinary recall still uses its recall grant.

The host offers the exact checked projections for delivery and confirms their content-bound receipt after model consumption. The service checks the receiving turn and its pending operation before unlocking exact follow-ups. It rechecks the same source grants before publishing any result. A primary REL with a source-bound turn grant can record the existing Freshness receipt upon confirmed consumption. Internal lookup and parent results do not write Freshness.

When a host resumes a turn, it can reconcile an operation from its durable confirmed delivery history. The Context controller checks the operation's original conversation, turn, REL and content digest against the new admitted turn and its current source grants.

The service seals the delivery payload before giving it to the host for durable status tracking. The sealed payload authenticates the governing profile, primary REL, scope and the existing operation identifier and digest. Managed encrypted RELs also bind the data key ID. Plain and passphrase-protected RELs use a private service delivery key. Identical preparations for the same proof produce the same opaque bytes. The service opens retained proofs under its current authorization before recovering their evidence.

### Governed REL management

The service offers existing Observation lists, retained revisions and exact evidence reads, Community preview, recompute and rename, and cross-REL Entity comparison and separation. Observation evidence must belong to the requested REL. Reading an exact cited Memory also requires Memory read in that scope.

An Entity pair identifies a recording REL and a peer REL with a scope for each. Listing and inspection require separate Browse grants. Comparing a pair or inspecting its cited Memory excerpts requires Memory read on both RELs. Recording a comparison, confirming separation and undoing separation each require the corresponding mutation grant on the recording REL. Recomputing and renaming a Community require separate grants on that Community's REL.

A separation review returns the existing operator preview and an expiring review ID tied to the same admitted service session. The operator's explicit commit rechecks the scoped grants and the reviewed evidence. The operator can recover a recorded decision using its durable action ID after reconnecting. Community calculation and identity model evaluation finish before the policy publication fence. The final write checks current grants for every involved REL.

### Restored policy review

An owner-local restore preserves the role catalog and audit history. The restored catalog gets a fresh session incarnation and records a pending review in a policy revision before publication. It refuses existing sessions and new member sign-ins from both OAuth paths. A trusted local recovery operator can inspect and edit the restored policy and then approve the exact reviewed revision. Stale approval fails. Restored members sign in again after approval.

### Copied-source processing

An attested capture first stages its native import receipt under the current source and PHY grants. After the staging fence is released, the service starts the existing owner processing worker for that import ID. The worker uses the receipt's verified namespace and destination, and rechecks the initiating grants at durable writes. The service retains one job per active REL. Provider work runs outside the policy fence.

At daemon startup, the service can resume an open receipt in the profile's canonical source namespace. The REL must still be bound to a scope and the exact recorded PHY must still be registered and mounted when present. The service uses its owner-local authority for these already accepted receipts and rechecks registration at publication. A prior host-specific namespace is resumed explicitly by its attested host with the original source identity, exact import ID and the Admit Work grant. Unavailable routes or destinations leave the accepted import available for a later resume.

Pause, Resume, and Retry apply distinct grants to the existing per-owner control journal. The service serializes these commands with worker dispatch. A pause survives daemon restart and asks any active worker to yield. A retry binds the existing held Episode cut, exact accepted copied receipt and its registered PHY. Replaying the same authorized retry can reconcile its durable intent. Member dispatch observes the journal without changing prior intents. Daemon restart can reconcile an accepted canonical intent under the current registered-owner fence.

## Roles and scopes

A role defines a tier, permissions and its available scopes. An assignment grants that role to a member in exactly one of those scopes. Assignments compose across explicit scopes. The profile owner's scoped actions also require assignments. Teams evaluates scope operations without a PHY. A REL request additionally requires the active registered PHY and an explicit link between the requested scope and the registered REL ID. A private PHY request must match the session's registered PHY. The caller applies existing source, owner-session and workflow checks to the authorized operation.

`Access` grants ordinary Mercury session creation, view and use and a source-bound turn capture. With the default read policy it also grants REL browse, recall, exact Memory reads, Archive search and source reads, Echo evidence, Pins and summary reads. Enabling finer reads requires the individual REL read permissions. Arbitrary capture staging, Memory edits, pruning, processing and maintenance have separate grants. The host supplies exact operation names through `Permission::Host`, such as `mercury.cancel_turn`. Every name includes at least two lower-case ASCII segments separated by dots. After the first letter, each segment accepts letters, digits, underscores and hyphens. Host operations are scoped, independently assignable and subject to the same delegated permission ceilings.

Owners can inspect full policy and audit history. Delegated administrators can list their administrative scopes and inspect a scope-projected role and membership view. `ReadAudit` grants audit reads for the named scope. The scoped response keeps changes affecting that scope and projects each receipt's scope metadata to it.

Creating, editing and assigning roles require separate administrative permissions. Each delegated action also needs an owner-configured limit in every affected scope. Managed role tiers must be strictly below both the limit and the role through which the actor exercises the administrative permission. A permission limit can authorize grants the delegate cannot personally use. A role allowlist permits assigning, revoking, retiring or narrowing existing listed roles. It cannot add grants to those roles. A delegate cannot edit any role they hold or change their own assignments or effective access. The catalog checks the ordered batch and the resulting references before commit. Retiring a role withdraws all its assignments in the same revision.

Scoped administration grants enrollment, member removal, PHY binding and REL scope binding separately. Delegated enrollment creates a Teams-derived membership anchored to the permitted scope. Enrollment establishes administrative jurisdiction and role assignments confer operation access. Member removal and PHY registration require a strictly higher administrative role in every scope affected by the target Teams membership. The delegate's own membership and the profile owner's membership are excluded. Adding a scope link for an existing registered REL requires binding authority in its existing scopes and in the destination. The catalog checks the delegate's resulting REL access on both bind and unbind. The profile owner controls profile settings, root owner registration, scope removal and recovery.

## Saving policy and fencing effects

Use `PolicyCatalog::apply` with the actor, expected revision, request ID and typed changes. Every accepted batch advances the revision once. Conflicting request IDs and stale saves fail without changing policy. A retry with its original request and a currently authorized actor returns the original receipt. Revoked actors cannot replay a receipt. The local owner can read receipts in revision order.

Admission uses `authorize` to check all required resources against one revision. `with_authorized_publication` rechecks the complete request while holding the same SQLite immediate transaction reservation used by policy saves, including across local processes. Its synchronous callback receives the current revision and performs the final durable write or queues the authorized disclosure before releasing the fence. Compare the captured admission revision in the callback when a capability requires an exact revision. For a liveness notice or a previously authorized collection, `with_admitted_publication` checks the actor under the same fence. A collection callback must compare the current revision with the revision used to authorize its contents before queueing the response. Acquire owner or outbox locks before the profile fence. Complete model calls, network work and preparation before entering it. Callbacks must avoid catalog reentry and deferred publication. A busy or unreadable catalog prevents authorization.

## Service admission and protected owners

The governing service accepts a signed one-use handoff from a configured host and confirms the current actor, Teams state and PHY registration in the shared policy catalog. Governed REL operations use the service that issued the session. Each operation binds its scope and exact permission before opening the owner. The service rechecks policy at the write and response boundary.

The profile directory contains admitted REL copies and a private custody directory. The operator registers the owner ID in policy and stages a quiesced REL in custody. Enrollment installs a verified plain or passphrase-protected copy. Conversion installs a verified service-managed encrypted copy. Encrypted enrollment records the source witness and the wrapped data key before committing the file. A restart can finish enrollment when the staged ciphertext matches that witness. Service requests use the installed owner and current profile grants. Direct read access to a plain file depends on the filesystem. Running services hold an exclusive profile directory lease.

Policy SQLite opens enforce `SQLITE_OPEN_NOFOLLOW`, `PRAGMA foreign_keys = ON`, and `trusted_schema = OFF`. Sealed backup artifacts apply distinct domain separation between policy and context-key payloads, bind final-chunk framing into AEAD AADs, enforce Unix `0o600`/`O_NOFOLLOW` and Windows reparse-point checks plus owner-only DACLs on private backup directories, and cap uncommitted separation reviews per session while preserving committed review idempotency. Local IPC clients run on a `current_thread` runtime with zeroized frame buffers and bounded Windows `ERROR_PIPE_BUSY` waits, and `CompanionOAuthLoopback` resets accepted sockets to blocking mode with zeroized header buffers.

## Related docs

- [Gateway and host lifecycle](gateway.md)
- [Owner sessions](owner-session.md)
- [Governance and protected REL specification](../planning/reliquary-governance-spec-2026-12-02.md)
- [Behavioral contracts](../development/behavioral-contracts.md)

## Notes

Use a protected service-account directory on a local filesystem with working SQLite locking. The package tests use synthetic login claims and disposable databases, including an interprocess revocation fixture. The login transport, protected storage and product-level gates belong to the respective service and owner components.
