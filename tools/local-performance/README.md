# Local performance runners

Use these opt-in runners on Windows from an isolated worktree. Copy the frozen inputs to a local evidence directory and keep the results there. Run with builds idle. Use the same optimized flags for each baseline and candidate. The runners check their own inputs and retain diagnostics for each process.

## Core owner admission

Build the probe and the detached verifier. Save the probe outside the target directory before building another revision.

```powershell
cargo build --release --locked --offline --features profile-diagnostics --example local_performance_open
cargo build --release --locked --offline --manifest-path cli/Cargo.toml
```

Supply a JSON file with one entry named `28d-rel` and another named `large-rel`. Each entry contains the exact Memory ID, revision, Archive conversation ID, and Archive node ID in that order. Select retained payloads using bounded Memory and Archive list operations on a copy. The runner independently verifies the owners, measures the application checkpoint miss and verified reopen, then demonstrates both the same-file suffix replay and the accepted write. The PHY uses full replay.

```powershell
python -B tools/local-performance/owner_open.py --rel $rel --phy $phy --large-rel $large `
  --witnesses $witnesses --verifier $cli --baseline $baselineExe --baseline-pin $baselineCommit `
  --build-flags $buildFlags --output $evidence
```

For a matched comparison, add `--candidate $candidateExe --candidate-pin $candidateCommit`. `result.json` summarizes the mode, range, and peak working set. `samples.jsonl` keeps each observation and the separate verification receipts sit beside it. Full-verification history uses the retained G5 runner and its original matching 2.0 and 2.1 inputs. [G5 evidence](../../docs/acceptance/g5-owner-open-and-recovery-2026-11-20.md)

## Signed Hermes startup

Use the pinned native host executable and the matching plugin `src` directory. Pass the Core runner's standalone REL and PHY verification receipts. Each invocation uses a fresh pair and measures both first response and verified restart. The host reports its admission events and the collector samples native counters. The Python counters are separate.

```powershell
python -B tools/local-performance/host_startup.py --binary $nativeHost --hermes-src $pluginSrc `
  --rel $rel --phy $phy --rel-verify $relReceipt --phy-verify $phyReceipt --output $evidence
```

## Native Mercury startup

Use the matching gateway executable and the Mercury `websocket` test executable built with its opt-in startup test. Provide the same copied pair and the stored Archive compatibility profile. Set `RELIQUARY_ARCHIVE_PROFILE_OUTPUT` to a new local JSON path when running the Archive test below. It writes the dimensions, normalization, reference probes and query vector used by the loopback fixture. The private RPC reads the copied REL from Mercury's writable General slot. Imported Archive may have no hits visible to the test profile. The report includes its visible hit count.

```powershell
python -B tools/local-performance/mercury_startup.py --gateway $gateway --test $websocketTest `
  --probe $coreProbe --rel $rel --phy $phy --rel-verify $relReceipt --phy-verify $phyReceipt `
  --embedding-profile $storedProfile --output $evidence
```

## Stored-vector Archive search and ordinary recall

`RELIQUARY_ARCHIVE_FIXTURE` must name a local REL 2.1 copy with a published Archive vector generation. Both checks emit `RELIQUARY_PERF` JSON rows when they finish their parity assertions. The Dream test uses an authored fixture and a local scripted endpoint held at classification while recall executes.

```powershell
$env:RELIQUARY_ARCHIVE_FIXTURE = $archiveRel
cargo test --release --locked --offline --test public_api archive_search_matches_reference_and_reopens -- --ignored --nocapture
cargo test --release --locked --offline --lib local_performance_recall_during_dream -- --ignored --nocapture
```

[Local performance spec](../../docs/planning/local-performance-spec-2026-12-01.md)
