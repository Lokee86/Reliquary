# Governance and protected REL acceptance

Parent index: [Acceptance evidence](INDEX.md)

## Purpose

Record the disposable Windows evidence for governing RELs and accepting Mercury's verified user identity.

## Overview

The fixtures use a policy profile with scoped members, a disposable REL and a registered PHY. They exercise the service from an independent client and from the native Mercury gateway.

## Protected owner evidence

- The policy catalog passed 11 focused tests and the child-process fence test. A save rechecks delegation, membership and operation grants. Restored entries require approval of the current policy revision before either login route opens.
- The Container suite passed 23 tests. The protected cases covered authenticated logical ranges, existing offsets, writable reopen, corrupt framing and a torn append. Owner-session passed 17 checkpoint tests, including encrypted startup state and recovery through authoritative replay.
- Core `2f921da8` passed all 14 focused governance tests. The service fixture recovered an interrupted conversion of a populated plain REL. It compared stable identity and history, added a Memory, reopened it, then rejected a write after Teams access was revoked. IPC exercised an authorized client on the restored mount.
- The signed standalone OAuth and hosted handoff fixtures selected the same registered PHY. The service rejected replay and policy revocation. The backup fixture verified protected owner and policy recovery. Context tests exercised opaque retained packages and authorized delivery confirmation.

## Mercury evidence

Mercury's disposable gateway fixture with sealed Core `4288bd10` used an actual enrolled Bot REL and a separate Group REL. It found the seeded Bot Memory via scripted inference, committed a Group copy to its registered owner, and refused General access and a submission after membership revocation. The service ran using isolated key custody and local IPC.

## Related docs

- [Protected owner and policy specification](../planning/reliquary-governance-spec-2026-12-02.md)
- [Profile governance](../architecture/governance.md)
- [CLI reference](../reference/cli.md)

## Notes

The fixtures use disposable files and local synthetic OAuth and inference. Release preparation qualifies configured production sign-in, installed Inspector clients and platform packages.
