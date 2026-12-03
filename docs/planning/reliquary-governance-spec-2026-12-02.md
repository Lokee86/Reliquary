# Reliquary governance and protected RELs

Parent index: [Planning](./INDEX.md)

## Purpose

Governed RELs need to apply the same permissions when used through Mercury, the Inspector, or the CLI. Today the Gateway checks coarse grants supplied by a trusted host, and a readable 2.1 owner file can be opened outside that host. This specification adds durable role policy, registered PHY admission, and encrypted REL storage. Existing host admission and publication fences are the starting point. [Gateway architecture](../architecture/gateway.md) · [Public product API](../public-product-api.md)

## Overview

This is the Reliquary side of the Mercury `Teams and gateway governance` specification. A person signs in once for a profile and acts through their registered PHY for REL operations. Mercury's Teams plugin edits one policy catalog through Reliquary governance. The Reliquary service is the authority for protected owner operations and holds the decryption keys. Inspector and CLI clients can use that service with Mercury shut down.

One optional governing profile is bound to a REL. A profile manages a set of RELs and registered PHYs. One PHY can be registered with multiple profiles. Current plain REL and PHY 2.1 files remain supported user formats. Governance is opt-in per REL. [Storage architecture](../architecture/storage.md)

The original implementation plan below included gateway-locked encryption. The current storage contract also supports plain RELs and standalone passphrase protection. The gateway catalog governs all registered RELs. An encrypted header supplies key routing for storage. [Storage and governance design](roadmap.md#rel-encryption-and-gateway-governance)

## Ownership and interfaces

| Owner | Responsibility |
| --- | --- |
| `reliquary-governance` | A small Rust library for the versioned profile database, identity bindings, roles, delegation, scope resolution, permission checks, and policy revisions. It builds without the memory service, Container, Mercury, or model dependencies. Teams can embed it with another memory provider or with memory off. |
| Central profile database | A SQLite database in the trusted profile data directory. Stores stable IDs for profiles, members, roles and scopes, verified sign-in bindings, PHY registrations, scope-to-REL mappings, assignments, delegated limits, policy revisions, and audit receipts. Teams and the Reliquary service use one database per profile on the gateway host. A standalone Reliquary setup keeps it with its service profile. |
| Reliquary Gateway and Root | Authenticate hosted and direct sessions, resolve the current registered PHY, mount protected owners, bind specific actions and resources to admission, and recheck authorization before effects or disclosure. Expose supported service and Root operations to host and inspection clients. |
| Container and owner-session | Read the protected header, seal and read ranges under a key supplied by the service, retain writer leases and repair rules, and verify encrypted checkpoints. Domain stores and Application retain their current record codecs and workflows. |
| Reliquary service and companion OAuth | The service owns keys and authorized owner operations. The companion sign-in is for direct standalone use. Mercury supplies proof of its existing OAuth login through Teams. Inspector and CLI use the same Reliquary service entry points. |

The database holds roles in full, including Mercury and Reliquary permissions and assignments. A PHY may keep per-profile settings and references. The gateway catalog associates a REL with its governing profile. A gateway-locked REL header identifies the key custodian. Both file types keep their stable owner IDs. Policy edits and revocations take effect through database transactions. Teams can administer and evaluate gateway permissions through the library while the memory service is off. Owner operations still use Root and the Gateway. [Owner session architecture](../architecture/owner-session.md)

### Policy model

- A member has a stable ID and a verified OAuth identity bound by issuer and subject. A trusted host assertion is short-lived and bound to the receiving service, governance profile, login and a one-use exchange challenge. Verify the issuer configured for that profile. Standalone OAuth resolves the same identity. Explicitly link independently verified accounts if a provider gives the two clients different subject IDs. Attach a PHY only through the profile's verified registration and bind the active PHY to the admitted session. Role assignments can exist for Mercury-only members. REL operations require the registered PHY.
- A role defines a tier and grants over named operations. An assignment binds a role to the member and its permitted scopes. Assignments compose by granting access across their explicit scopes. Use stable scope IDs and REL owner IDs. Scope membership, mounted REL parent links, file paths, and file possession are each insufficient on their own to authorize another owner.
- Basic scope **Access** includes Mercury session viewing and use in that scope, and the corresponding REL's Inspector browsing, recall and exact source reads. When a profile enables finer read grants, apply the specified recall, browse, Archive and Echo controls at the same operation checks. Keep memory and gateway mutation grants individually assignable. A host scope Access edit in Teams uses the governance API to apply the REL access from the same policy change.
- **Create Roles**, **Edit Roles**, and **Assign Roles** are independent administrative permissions. Assign covers granting and revoking role assignments. Editing can retire a role and its effective grants in one save. Delegation authorizes lower tiers in explicitly allowed scopes and is bounded by the roles or permission sets the delegate may manage. A delegate can grant a permission they cannot exercise. Reject a delegated transaction that changes the delegate's role assignments, edits any role they hold, changes their effective access, or lets a lower role carry authority above the delegated ceiling. Apply these checks to the resulting policy before commit. The trusted profile owner establishes the initial roles and recovery access.
- Expose typed create, edit, assign, revoke, register and scope-management operations with actor context and an expected policy revision. Commit the updated policy and an audit receipt in one transaction. Make retries recognizable by request ID and arguments. Audit metadata identifies the actor, affected scopes and action. Keep secrets and Memory or transcript content out of these records.

### Reliquary permissions

| Family | Operations to gate |
| --- | --- |
| Access and source reads | Browse owner summaries, Memories, Entities, relationships, Observations and graph projections. Recall and exact Memory reads. Search Archive and read exact Archive and Echo evidence. Read Pins and summary status within the granted owner. |
| Source operations | Stage capture, import Archive and Echo, withdraw a deleted source, or apply a committed rewind. Host callbacks and configured processing workers use their explicit scoped capabilities and existing provenance checks. |
| Memory and Ego | Create a Memory, edit or supersede it, tombstone it, and physically prune eligible history. Create, edit and delete REL Pins. Edit, replace or retire REL summary topics and points. Private PHY Pins, Identity and summary follow the registered PHY's existing authorization. |
| Graph and Perception | Add or remove associations and graph edges, retire an Entity, create or retire a Relationship, recompute Communities, manage Observations and their review, and record, confirm or undo cross-REL Entity decisions. Operations touching multiple owners independently check access to each source and write authority to the recording owner. |
| Owner, topology and data transfer | Create or attach an owner, detach or reopen a mount, edit REL parents, verify or repair, back up or restore, export or copy, reconcile, and administer governing profiles and key recovery. Separate read-only inspection from destructive maintenance. |
| Processing and settings | View diagnostics and operator status, admit or stop work, pause, resume and retry held work, and modify processing, Freshness or Switchboard settings. Existing worker loops operate under scoped service authority. Starting a worker from a client requires the initiating operation grant. |

The implementation maps existing Root and Gateway commands to these actions at the operation boundary and introduces separate checks for distinct effects. Coarse trusted-host grants remain the compatibility seam for ungoverned deployments. Governed admission resolves operation rights from the current policy, including for any tunnel exposed by the Inspector, CLI or host. Scope access can authorize capture from a turn through its existing source binding. Direct Memory edits, pruning, and operator processing controls require their own permissions. [Existing management surfaces](../public-product-api.md#api-families)

### Admission, recall and revocation

A governed owner can be used through the service only after the owner and governing profile match the file registration. Inspector and CLI read the protected header to locate a configured, trusted profile. A protected file is shown as locked when that service or its authorization is unavailable. With an authenticated PHY session, permitted inspection and maintenance go through the same boundary as host requests. A direct file open or repair path must require the same protected access to the bytes.

For every turn, recall uses the active PHY and RELs that are both in scope for the active REL and accessible to that PHY. Reuse the existing Core topology and source checks for retrieval hints, actual recall, exact evidence, and citations. The existing PHY capture rules apply. Session-level authorization remains scoped to the host's General, project, bot or group resource. Governed Archive search may include bounded copied-source excerpts under the selected REL's search grant. The service indexes the accepted Archive as part of governed copy processing before reporting the import ready. Search resolves each excerpt from the matched passage at the accepted Archive cut. The excerpt uses the Archive text and its validated copied receipt. A host also checks its current source binding and pending source changes before sharing an excerpt. Archived chats can still supply evidence. A deleted chat or a removed turn cannot.

Admission binds the actor, session, operation and resource to the current policy revision. A policy save is effective at commit. Recheck current grants before committing a protected mutation and before sending a result, stream event, approval or replayed receipt. Serialize each final authorization and protected publication against policy saves with a short profile fence shared across the service and gateway processes. Define lock order with the owner writer and keep model calls outside the fence. On revision changes, invalidate affected sessions and capabilities and notify connected hosts to remove revoked views. Client notifications are a usability mechanism. The authority gates every effect even if notification is delayed. Full member revocation blocks re-entry and ends that member's sessions. The profile records the Teams admission state. Disabling Teams withdraws member access derived from Teams at the service as well as the gateway. The service enforces that state on a direct login for the same identity. Trusted owner recovery remains available. [Host admission and revocation](../../src/host_admission.rs)

## Protected storage and key custody

- **Disk format.** Add a distinct protected container version with a small readable header containing the owner ID, governing profile ID, key ID and format metadata. Use configured profile discovery. Treat header fields as hints until cryptographically verified. Authenticate them as part of the format. Current 2.1 readers refuse protected files cleanly.
- **Framing.** Retain the inner REL stream and logical offsets behind an authenticated, seekable encryption layer. A converted REL preserves its 2.1 owner ID, inner header and logical history byte-for-byte. Use XChaCha20-Poly1305 with independent system-random nonces for sealed chunks and domain-separated keys for owner data and derived checkpoints. Bind chunks to the authenticated header, kind and logical range. Authenticate framing and ordered boundaries. Append seals complete frames or bounded groups as new data. Reads decrypt the needed ranges. Retain verified checkpoint admission, suffix replay and lazy history. Detect tampering and handle interrupted append through existing explicit repair semantics. Use a distinct private checkpoint version for protected caches.
- **Coverage.** Encrypt authoritative bytes, all data-bearing checkpoints and caches produced by Reliquary, and protected backups. Keep decryption in the service, in memory. A client receives authorized results. Require a distinct export grant for a deliberate plaintext export. Worker and transport logs keep only safe operational metadata.
- **Keys.** Generate a random data key per REL. Store its wrapped form under its key ID, bound to profile and owner. Provision a profile wrapping key in the service account's protected key store. Reuse the existing OS credential-store integration where applicable. A headless deployment must provision an OS-protected service secret before enrolling protected owners. Keep policy files, key access and the service control socket within trusted service accounts. Scoped interactive tools run with a boundary that cannot reach these resources. [Existing key storage](../os-master-key-store-spec-2026-11-08.md)
- **Recovery.** Include the durable policy catalog, wrapped key versions and encrypted owners in a verified backup. Supply an encrypted recovery bundle for the profile wrapping key. Bind it to the profile and seal it with a separately generated high-entropy owner recovery secret. Give the secret to the owner through a trusted local flow for storage apart from the backup. Restore with owner-local authority, fresh login sessions, and explicit review of restored memberships and grants before reopening member admission. A missing key or invalid tag leaves an owner locked. Routine member revocation withdraws the service grant immediately. Wrapping-key rotation rewraps data keys and updates the recovery bundle. Data-key rotation is an explicit verified rewrite when needed.

## Migration strategy

The compatibility boundary is the existing plain REL and PHY 2.1 file format and the supported host APIs used for ungoverned installs. Keep compatibility at those boundaries. Governed REL operations use the service's authorized read and write path.

Governing an existing REL is an explicit, create-only conversion under a quiesced owner lease. Verify stable identity, history, source receipts and persisted positions on the encrypted destination. Record a durable conversion intent, sync and verify the candidate, then publish the registered protected destination and governing association. Fence normal opens while the intent is unsettled. On restart, reconcile the intent to the verified registered destination or the uncommitted original. Before acknowledgement, retire the original from normal host routing and place any retained plaintext source in owner-only custody. A previously exported plaintext copy requires the operator's separate handling. For a new owner, create its protected file before admitting data.

The internal integration window starts with the protected Container handle and ends when all owner open, verify, repair, copy, checkpoint and restore paths route through it. Build and test the affected package during that window. Land the service and all public paths as one coherent integration, then pin Mercury. Existing plain 2.1 open remains available for the external compatibility boundary. [Verified copy prior art](owner-history-migration-plan-2026-11-18.md) · [Checkpoint acceptance](rel-checkpoint-open-plan-2026-11-20.md)

## Implementation plan

| Work | Depends on | Deliverable |
| --- | --- | --- |
| R1. Policy catalog and delegation | — | Define IDs, grants, member and PHY bindings, schema, role mutation and revision fencing in `reliquary-governance`. Record dependency ownership and expose the library contract to Teams. |
| R2. Protected Container and recovery | R1 IDs | Build authenticated range reads and appends, key handling, encrypted checkpoints and verified conversion, backup and restore. Update leased reads and owner open paths once. |
| R3. Service admission and operation gates | R1, R2 | Add hosted assertion exchange and standalone OAuth, service-held mounts and action checks, and revocation fencing at disclosure and writes. Provide the shared governed inspection API and update the CLI. Have Inspector consumers use the same API for protected opens. |
| R4. Integration and release handoff | R3, Mercury M4 | Verify the Core and Mercury pins together on a disposable team profile. Document provisioning and recovery, errors, public and CLI contracts, and the protected format. Ship through the normal repo release gates. |

## Focused verification and completion

1. **Policy and identity.** Use a loopback identity fixture and a profile with an owner and two members. Verify alternate login paths resolve the same registered PHY, a foreign assertion is refused, and a project admin can assign a permitted lower role. Exercise rejected self-assignment, edits to a held role, and attempts to create higher authority through a lower role. Verify a role save advances the single policy revision.
2. **Open, append and recover.** Convert one disposable 2.1 REL with existing history and a checkpoint. Compare owner identity, history and receipts, append a turn, and verify it on reopen. Inspect encrypted artifacts for known fixture text. Test a corrupted chunk or wrong key, an interrupted conversion, and owner recovery of the protected backup. Check plain 2.1 reopen independently. Use the existing checkpoint fixture to confirm protected warm open and lazy older-history reads use the intended path. [Owner-session verification](../development/workflow.md)
3. **Public authorization.** Through the Root/service and the real Inspector/CLI entry points, exercise an authorized read and write, a granted and a denied parent REL, and a paused result revoked during execution. Verify the late result and mutation are fenced. Open from standalone clients with Mercury stopped and verify the service remains the authority. Verify a supported Inspector consumer against the protected open contract when qualifying that client for release. Reuse this fixture for Mercury's final end-to-end check. [Existing Gateway acceptance](../g3-gateway-acceptance-2026-11-05.md)

Completion requires a single authority for each governed REL and a single role catalog, live revocation on all supported entry points, verified recovery, and the existing locked Core, CLI and external-consumer integration gates. Run the repository dependency, documentation and build checks at the final integration gate. Record evidence from disposable fixtures using scripted inference.

## Out of scope

Cross-project session transfers, agent-to-agent authority, encrypted PHY migration, offline member decryption, policy replication across gateway hosts, and inference benchmarking. Stock Hermes compatibility is qualified against the existing host in the Mercury companion plan. Inspector UIs maintained in other repositories can adopt the supported service API with their own client pin.

## Related docs

- [Runtime Gateway](../architecture/gateway.md)
- [Storage and durable state](../architecture/storage.md)
- [Public product API](../public-product-api.md)
- [CLI reference](../reference/cli.md)
- [Current roadmap](roadmap.md)

## Notes

Local implementation and fixture evidence is recorded in the acceptance notes. Production sign-in and Inspector client qualification are release checks. [Governance acceptance](../acceptance/governance-acceptance-2026-12-02.md)

The follow-up implemented standalone passphrase protection in Core and gateway policy for plain and encrypted RELs. [Storage and governance design](roadmap.md#rel-encryption-and-gateway-governance)
