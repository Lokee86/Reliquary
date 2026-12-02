"""Benchmark ordinary Root owner admission in fresh processes on Windows."""

import argparse
import json
from pathlib import Path
import platform
from queue import Queue
import statistics
import subprocess
from threading import Thread
import time

from artifacts import rel_checkpoint_slot, sha256, stage_copy
from process_counters import collect_process_counters


def capture_mount(binary, command, failure_log):
    # The probe waits at admission so the process counters exclude the history
    # reads, append and writer quiescence. Its own clock excludes this handshake.
    with failure_log.open("xb") as errors:
        started = time.perf_counter_ns()
        with subprocess.Popen(
            [binary, "--hold-for-sample", *command],
            stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=errors, text=True,
        ) as child:
            try:
                line = Queue(maxsize=1)
                Thread(target=lambda: line.put(child.stdout.readline()), daemon=True).start()
                if line.get(timeout=180).strip() != "MOUNTED":
                    raise RuntimeError("probe did not report a successful admission")
                process_elapsed_ns = time.perf_counter_ns() - started
                counters = collect_process_counters(child.pid)
                output, _ = child.communicate(input="\n", timeout=180)
                if child.returncode:
                    raise RuntimeError("probe did not finish")
            except BaseException:
                if child.poll() is None:
                    child.kill()
                raise
    return {**json.loads(output), "process_elapsed_ns": process_elapsed_ns, "process": counters}


def verify(binary, kind, owner, receipt):
    result = subprocess.run([binary, kind, "verify", owner], capture_output=True, check=False,
                            timeout=180)
    if result.returncode:
        receipt.with_suffix(".stderr").write_bytes(result.stderr)
        raise RuntimeError(f"{kind} full verification failed")
    receipt.write_bytes(result.stdout)
    parsed = json.loads(result.stdout)
    if parsed["verified"] is not True or parsed["owner"]["format"] != "2.1":
        raise RuntimeError(f"{kind} verification failed")
    return parsed["owner"]


def witness_cut(witness):
    return {key: witness[key] for key in ("cut", "memory", "archive")}


def run_case(binary, verifier, name, kind, source, pin, expected, selectors, directory):
    directory.mkdir()
    copy = directory / f"owner.{kind}"
    stage_copy(source, copy, pin)
    slot = rel_checkpoint_slot(copy) if kind == "rel" else None
    if slot is not None and slot.exists():
        raise RuntimeError(f"{name} copy already has a checkpoint")

    def measure(label, action, expected_mode, checkpoint, witness=selectors):
        diagnostics = directory / f"{label}-diagnostics"
        command = [kind, action, copy, diagnostics, expected["owner_id"], *witness]
        row = capture_mount(binary, command, directory / f"{label}.stderr")
        if row["open_mode"] != expected_mode or row["checkpoint"] != checkpoint:
            raise RuntimeError(f"{name} {label}: unexpected mode "
                               f"{row['open_mode']}/{row['checkpoint']}")
        print(f"{directory.parent.name}/{name}/{label}: {row['mount_ms']:.2f} ms", flush=True)
        return row

    results = {}
    if kind == "phy":
        row = measure("empty", "read", "full_replay", None)
        if row["owner"] != expected or sha256(copy) != pin:
            raise RuntimeError("PHY admission differs from full verification")
        return {"empty": row}

    cold = measure("empty", "seed", "full_replay", "miss")
    checkpoint_bytes = slot.stat().st_size
    exact = measure("exact", "seed", "exact_checkpoint", "accepted")
    if cold["owner"] != expected or exact["owner"] != expected or sha256(copy) != pin:
        raise RuntimeError(f"{name}: warm or cold cut differs from full verification")
    if witness_cut(cold["witness"]) != witness_cut(exact["witness"]):
        raise RuntimeError(f"{name}: historical read differs after reopen")
    results["empty"] = cold
    results["exact"] = {**exact, "checkpoint_bytes": checkpoint_bytes}

    if name == "large-rel":
        write = measure("append", "append", "exact_checkpoint", "accepted", ())
        commit = write["append"]
        if write["owner"] != expected or commit["suffix_bytes"] <= 0:
            raise RuntimeError("append did not start from the verified cut")
        appended = (commit["memory_id"], str(commit["revision"]), *selectors[2:])
        suffix = measure("suffix", "seed", "seeded_suffix_replay", "accepted", appended)
        if (suffix["witness"]["memory"]["body_id"] != commit["body_id"]
                or suffix["witness"]["memory"]["revision"] != commit["revision"]
                or suffix["owner"]["memory_version"] != commit["memory_version"]
                or suffix["witness"]["archive"] != exact["witness"]["archive"]):
            raise RuntimeError("suffix replay did not serve the committed Memory and retained Archive turn")
        full = directory / "suffix-full-verification.rel"
        stage_copy(copy, full, sha256(copy))
        if verify(verifier, kind, full, directory / "suffix-full.json") != suffix["owner"]:
            raise RuntimeError("suffix replay differs from independent full verification")
        results["append"] = write
        results["suffix"] = {**suffix, "checkpoint_bytes": checkpoint_bytes}
    return results


def summarize(rows):
    summary = {}
    for row in rows:
        key = f"{row['version']}/{row['input']}"
        summary.setdefault(key, {})
        for mode, metrics in row["opens"].items():
            summary[key].setdefault(mode, []).append(metrics)
    for cases in summary.values():
        for mode, samples in cases.items():
            times = [sample["mount_ms"] for sample in samples]
            peak = [sample["process"]["peak_working_set_bytes"] for sample in samples]
            cases[mode] = {
                "samples": len(times),
                "median_mount_ms": statistics.median(times),
                "range_mount_ms": [min(times), max(times)],
                "peak_working_set_bytes": max(peak),
            }
    return summary


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for key in ("rel", "phy", "large-rel", "witnesses", "verifier", "baseline", "output"):
        parser.add_argument(f"--{key}", type=Path, required=True)
    parser.add_argument("--candidate", type=Path)
    parser.add_argument("--baseline-pin", required=True)
    parser.add_argument("--candidate-pin")
    parser.add_argument("--build-flags", required=True)
    parser.add_argument("--samples", type=int, choices=(1, 3, 5), default=3)
    args = parser.parse_args()
    if bool(args.candidate) != bool(args.candidate_pin):
        parser.error("--candidate and --candidate-pin are required together")

    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    variants = [("baseline", args.baseline.resolve(strict=True), args.baseline_pin)]
    if args.candidate is not None:
        variants.append(("candidate", args.candidate.resolve(strict=True), args.candidate_pin))
    captures = []
    fixtures = []
    binaries = {
        label: {"source_pin": pin, "binary_sha256": sha256(binary)}
        for label, binary, pin in variants
    }
    verifier = args.verifier.resolve(strict=True)
    verifier_sha = sha256(verifier)
    selectors = json.loads(args.witnesses.read_bytes())
    for label, kind, path in (
        ("28d-rel", "rel", args.rel), ("28d-phy", "phy", args.phy),
        ("large-rel", "rel", args.large_rel),
    ):
        source = path.resolve(strict=True)
        pin = sha256(source)
        verify_copy = out / f"verify-{label}.{kind}"
        stage_copy(source, verify_copy, pin)
        owner = verify(verifier, kind, verify_copy, out / f"verify-{label}.json")
        witness = tuple(map(str, selectors[label])) if kind == "rel" else ()
        if kind == "rel" and len(witness) != 4:
            parser.error(f"{label} requires Memory ID, revision, conversation and node")
        fixtures.append((label, kind, source, pin, owner, witness))

    with (out / "samples.jsonl").open("x", encoding="utf-8") as audit:
        for trial in range(args.samples):
            for version, binary, _ in (variants if trial % 2 == 0 else reversed(variants)):
                run = out / f"{trial + 1}-{version}"
                run.mkdir()
                for label, kind, source, pin, owner, witness in fixtures:
                    opens = run_case(binary, verifier, label, kind, source, pin,
                                     owner, witness, run / label)
                    row = {"sample": trial + 1, "version": version, "input": label, "opens": opens}
                    audit.write(json.dumps(row) + "\n")
                    audit.flush()
                    captures.append(row)
    for label, binary, _ in variants:
        if sha256(binary) != binaries[label]["binary_sha256"]:
            raise RuntimeError(f"{label} binary changed during the benchmark")
    if sha256(verifier) != verifier_sha:
        raise RuntimeError("verification binary changed during the benchmark")
    for label, _, source, pin, _, _ in fixtures:
        if sha256(source) != pin:
            raise RuntimeError(f"{label} source changed during the benchmark")
    for label, kind, _, _, _, _ in fixtures:
        if kind != "rel":
            continue
        matching_witnesses = [
            witness_cut(row["opens"]["exact"]["witness"])
            for row in captures if row["input"] == label
        ]
        if any(witness != matching_witnesses[0] for witness in matching_witnesses):
            raise RuntimeError(f"{label} historical read varies between runs or builds")
    report = {
        "platform": platform.platform(), "processor": platform.processor(),
        "build_flags": args.build_flags, "binaries": binaries, "verifier_sha256": verifier_sha,
        "inputs": {label: {"sha256": pin, "bytes": source.stat().st_size}
                   for label, _, source, pin, _, _ in fixtures},
        "summary": summarize(captures),
    }
    (out / "result.json").write_text(json.dumps(report, indent=2) + "\n", encoding="utf-8")


if __name__ == "__main__":
    main()
