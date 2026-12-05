# Governance and protected REL acceptance

Parent index: [Acceptance evidence](./INDEX.md)

## Purpose

Record the disposable Windows evidence for governing RELs and accepting Mercury's verified user identity.

## Overview

The fixtures use a policy profile with scoped members, a disposable REL and a registered PHY. They exercise the service from an independent client and from the native Mercury gateway.

## Protected owner evidence

- The policy catalog passed 11 focused tests and the child-process fence test. A save rechecks delegation, membership and operation grants. Restored entries require approval of the current policy revision before either login route opens.
- The Container suite passed 23 tests. The protected cases covered authenticated logical ranges, existing offsets, writable reopen, corrupt framing and a torn append. Owner-session passed 17 checkpoint tests, including encrypted startup state and recovery through authoritative replay.
- Core `e8bdcc9e` passed all 15 focused governance tests. The service fixture recovered an interrupted conversion of a populated plain REL. It compared stable identity and history, added a Memory, reopened it, and produced a verified encrypted copy under a separate grant. IPC exercised an authorized client on the restored mount and rejected a write after Teams access was revoked.
- The signed standalone OAuth and hosted handoff fixtures selected the same registered PHY. The service rejected replay and policy revocation. The backup fixture verified protected owner and policy recovery. Context tests exercised opaque retained packages and authorized delivery confirmation.
- The protected terminal Memory prune fixture verified an encrypted result while keeping the input ciphertext byte-identical. The existing plain prune cases also passed. The governed management fixture verified Community recomputation and cross-REL Entity separation. It withdrew a peer's access during scripted evaluation and confirmed that the attempted comparison did not publish.
- The processing fixture kept a copied import paused across service restart, resumed its original receipt, and withdrew the exact copied source after processing. The durable retry fixture passed both interruption boundaries and confirmed that an unrelated resume leaves a pending retry for its original authorized request.

## Concurrent users and service limits

Two independent service profiles each admitted two members and reopened a protected REL. Twelve writers per profile started together and retried their writes with the same request IDs. Different members reused the same IDs in the same owner. The 24 writes returned 24 distinct Memory IDs and each retry returned its original ID and revision. Each REL reopened with twelve Memories. A session from the first profile failed admission to the second profile.

A profile rejected another session at its 4,096-session limit. An admitted session could still run and the other profile could still admit a member. The focused checks also passed independent IPC requests, rejection of frames above 1 MiB, and cross-process serialization of a publication against revocation.

## Optional REL encryption

The six Windows service fixtures passed. The same authorization test enrolled a plain REL without a key catalog, enrolled a portable REL with its existing passphrase, and recovered a staged gateway-locked REL. Each mode copied and reopened the owner, retained the write, and refused a subsequent write after revocation. The Context fixture sealed retained receipts in all three modes. The backup fixture restored both plain and gateway-locked owners and recovered the service's private Context key.

The 24 Container tests and 15 CLI fixtures passed on Windows. The standalone CLI created and reopened a portable REL after a write, refused an incorrect passphrase, and verified an encrypted copy of a populated REL while preserving the original file. Portable tail repair removed a torn append and restored the exact prior bytes.

## Mercury evidence

The three governed gateway tests passed on the Mercury integration pinned to Core `0201b849`. The disposable gateway fixture opened the enrolled Bot's existing protected REL and a separate Group REL. It recalled a seeded Bot Memory and captured native turns in both owners. It withdrew Group scope access while keeping the Bot source available. Group rewind, archive and delete were driven through the gateway. The corresponding copied source lost its suffix, stayed readable under archive, and became unavailable under deletion. The service ran using isolated key custody and local IPC.

## Packaged Mercury write and reopen

The Windows portable package built at Mercury `a25ed7f` embeds Core `6f30d87d`. The test ran `Hermes.exe` from the unpacked archive with a disposable profile and scripted loopback provider. A normal chat called `create_memory` and committed a Memory to the profile's REL. After the gateway stopped and restarted, it returned the same saved receipt. The Reliquary v0.2.4 CLI independently verified the copied REL and read the exact Memory ID, revision and text without changing the file's checksum. [Package build](https://github.com/Lokee86/hermes-rust-rewrite/actions/runs/47118436394) · [Packaged write and reopen check](https://github.com/Lokee86/hermes-rust-rewrite/actions/runs/47125626066)

## Related docs

- [Protected owner and policy specification](../planning/reliquary-governance-spec-2026-12-02.md)
- [Profile governance](../architecture/governance.md)
- [CLI reference](../reference/cli.md)

## Notes

The fixtures use disposable files, synthetic OAuth and scripted inference. Release preparation qualifies the production Google registration, the installed Inspector's protected open and the platform packages.
