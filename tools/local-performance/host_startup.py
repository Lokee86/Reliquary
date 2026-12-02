"""Measure cold native-host startup through the first ordinary REL response.

Each case gets fresh copies of the same verified REL/PHY pair and a separate
Hermes profile. The restart case primes and verifies the native REL checkpoint
before measuring its restart. Reports contain timings, counters, and hashes;
they never contain owner content or the generated service credential.
"""

import argparse
import json
import os
from pathlib import Path
import secrets
import sys
import time

from artifacts import rel_checkpoint_slot, sha256, stage_copy
from process_counters import collect_process_counters


SESSION = "local-performance-host"


def verified_owner_id(path: Path) -> str:
    value = json.loads(path.read_bytes())
    owner = value.get("owner", value)
    identifier = owner.get("owner_id")
    if not isinstance(identifier, str) or len(identifier) != 32:
        raise ValueError(f"verification manifest has no owner id: {path.name}")
    return identifier


def admission_rows(log: Path, previous_lines: int, restart: bool) -> list[dict]:
    lines = log.read_text(encoding="utf-8").splitlines()[previous_lines:]
    rows = [
        row for row in map(json.loads, lines)
        if row["operation"] == "owner_open" and row["phase"] == "admission"
        and row["outcome"] == "completed"
    ]
    rel = [row for row in rows if row["owner_kind"] == "rel"]
    expected = ("exact_checkpoint", "accepted") if restart else ("full_replay", "miss")
    if not rel or (rel[0]["open_mode"], rel[0]["checkpoint"]) != expected:
        raise RuntimeError("signed host did not use the expected first REL admission")
    if not any(row["owner_kind"] == "phy" for row in rows):
        raise RuntimeError("signed host did not admit the configured PHY")
    return rows


def dashboard(host, settings, binding, owner, operation, arguments):
    request = {
        "protocol_version": 1,
        "request_id": "startup-first-rel-response",
        "operation": operation,
        "profile_id": settings.profile_id,
        "principal_id": binding.user_id,
        "session_id": None,
        "owner_id": owner["owner_id"],
        "generation": owner["generation"],
        "cut": owner["cut"],
        "expected_revision": None,
        "idempotency_key": None,
        "arguments": arguments,
    }
    return host.read_dashboard_request(request, None)["response"]


def start_and_read(settings, token, expected):
    from reliquary_hermes.client import HostClient

    marks = {}

    class ObservedHost(HostClient):
        def _read_discovery(self):
            discovery = super()._read_discovery()
            if discovery is not None and "process_ready" not in marks:
                marks["process_ready"] = {
                    "elapsed_ns": time.perf_counter_ns() - started,
                    "process": collect_process_counters(self._process.pid),
                }
            return discovery

    host = ObservedHost(settings.state_dir, settings.profile_id, settings.principal_id,
                        token, binary=settings.binary)
    python_before = collect_process_counters(os.getpid())
    started = time.perf_counter_ns()
    try:
        host._launch()
        launched = time.perf_counter_ns()
        process = host._process
        if process is None or process.poll() is not None:
            raise RuntimeError("native host process exited during launch")
        marks["process_launch"] = {
            "elapsed_ns": launched - started,
            "process": collect_process_counters(process.pid),
        }
        binding = host.attach(SESSION)
        attached = time.perf_counter_ns()
        if (binding.rel_id, binding.user_id) != (expected["REL"], expected["PHY"]):
            raise RuntimeError("signed host attach returned unexpected owner identities")
        marks["signed_attach"] = {
            "elapsed_ns": attached - started,
            "process": collect_process_counters(process.pid),
        }
        topology = host.read_dashboard_topology(SESSION)
        rows = {row["owner_kind"]: row for row in topology["owners"]}
        rel = rows.get("REL")
        phy = rows.get("PHY")
        if (rel is None or rel["owner_id"] != expected["REL"] or
                phy is None or phy["owner_id"] != expected["PHY"]):
            raise RuntimeError("signed topology did not expose the verified owner pair")
        response = dashboard(host, settings, binding, rel, "ui.memory_list",
                             {"filters": {}, "limit": 20})
        finished = time.perf_counter_ns()
        if response.get("status") != "ok" or not isinstance(response.get("result"), dict):
            raise RuntimeError("native gateway returned no successful REL-backed response")
        result = response["result"]
        if not result.get("items") or not isinstance(result["items"], list):
            raise RuntimeError("REL memory-list response failed its ordinary response shape")
        marks["first_rel_response"] = {
            "elapsed_ns": finished - started,
            "process": collect_process_counters(process.pid),
            "response_item_count": len(result["items"]),
        }
        python_after = collect_process_counters(os.getpid())
        marks["python"] = {
            **python_after,
            "cpu_ns": python_after["cpu_ns"] - python_before["cpu_ns"],
            "logical_read_bytes": python_after["logical_read_bytes"] - python_before["logical_read_bytes"],
            "logical_write_bytes": python_after["logical_write_bytes"] - python_before["logical_write_bytes"],
        }
        return host, marks, topology
    except BaseException:
        host.cancel_startup()
        raise


def stop_gracefully(host, state_dir: Path) -> None:
    process = host._process
    if process is None:
        return
    # A clean runtime detach asks the native host to flush owner state and exit.
    try:
        host.attach_runtime(None)
        host.detach_runtime()
        code = process.wait(timeout=15)
    except Exception:
        host.cancel_startup()
        raise
    if code != 0:
        raise RuntimeError(f"native host exited with status {code}")
    if (state_dir / "discovery.json").exists():
        raise RuntimeError("native host left its discovery record after clean shutdown")


def configure_profile(profile: Path, binary: Path, rel: Path, phy: Path,
                       profile_id: str, principal_id: str) -> None:
    state = profile / "reliquary"
    state.mkdir(parents=True)
    from reliquary_hermes.validation import canonical

    owners = {
        "profile_id": profile_id, "principal_id": principal_id,
        "main_rel": str(rel), "active_phy": str(phy),
        "projects": {}, "session_projects": {},
    }
    (state / "owners.json").write_bytes(canonical(owners))
    (state / "provider.json").write_bytes(canonical({"binary": str(binary)}))


def run_case(args, case: str, *, restart: bool) -> dict:
    case_dir = args.output / case
    if case_dir.exists():
        raise FileExistsError(f"case output already exists: {case_dir}")
    case_dir.mkdir(parents=True)
    profile = case_dir / "profile"
    profile.mkdir()
    rel_copy, phy_copy = case_dir / "owner.rel", case_dir / "owner.phy"
    before = {"REL": sha256(args.rel), "PHY": sha256(args.phy)}
    stage_copy(args.rel, rel_copy, before["REL"])
    stage_copy(args.phy, phy_copy, before["PHY"])
    expected = {"REL": verified_owner_id(args.rel_verify),
                "PHY": verified_owner_id(args.phy_verify)}
    slot = rel_checkpoint_slot(rel_copy)
    if slot.exists():
        raise FileExistsError("a checkpoint already exists for this disposable owner path")
    profile_id = f"perf-{case.replace('_', '-')}-profile"
    principal_id = f"perf-{case.replace('_', '-')}-principal"
    from reliquary_hermes.settings import Settings

    configure_profile(profile, args.binary, rel_copy, phy_copy, profile_id, principal_id)
    settings = Settings(profile / "reliquary", profile_id, principal_id, args.binary)
    token = secrets.token_hex(32)
    log = settings.state_dir / "diagnostics.jsonl"
    previous_lines = 0
    checkpoint_bytes = None
    if restart:
        primer, _, _ = start_and_read(settings, token, expected)
        stop_gracefully(primer, settings.state_dir)
        admission_rows(log, 0, False)
        previous_lines = len(log.read_text(encoding="utf-8").splitlines())
        checkpoint_bytes = slot.stat().st_size

    host, timings, _ = start_and_read(settings, token, expected)
    stop_gracefully(host, settings.state_dir)
    admissions = admission_rows(log, previous_lines, restart)
    if {"REL": sha256(rel_copy), "PHY": sha256(phy_copy)} != before:
        raise RuntimeError("read-only startup changed staged owner bytes")
    return {
        "case": case,
        "host_sha256": sha256(args.binary),
        "input_owner_sha256": before,
        "milestones": timings,
        "checkpoint_bytes": checkpoint_bytes,
        "admissions": admissions,
        "clean_shutdown": True,
        "owner_bytes_unchanged": True,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--binary", type=Path, required=True,
                        help="pinned native Hermes host executable")
    parser.add_argument("--hermes-src", type=Path, required=True,
                        help="pinned Hermes checkout containing reliquary_hermes source")
    parser.add_argument("--rel", type=Path, required=True, help="verified 28-day REL source")
    parser.add_argument("--phy", type=Path, required=True, help="verified paired PHY source")
    parser.add_argument("--rel-verify", type=Path, required=True,
                        help="JSON verification receipt for the REL owner")
    parser.add_argument("--phy-verify", type=Path, required=True,
                        help="JSON verification receipt for the PHY owner")
    parser.add_argument("--output", type=Path, required=True,
                        help="new disposable output directory for profiles and JSON report")
    args = parser.parse_args()
    args.binary = args.binary.resolve(strict=True)
    args.hermes_src = args.hermes_src.resolve(strict=True)
    for name in ("rel", "phy", "rel_verify", "phy_verify"):
        setattr(args, name, getattr(args, name).resolve(strict=True))
    args.output = args.output.resolve()
    if not args.binary.is_file() or not (args.hermes_src / "reliquary_hermes").is_dir():
        parser.error("binary and Hermes source paths must identify the pinned artifacts")
    if args.output.exists() and any(args.output.iterdir()):
        parser.error("output directory must be new or empty")
    args.output.mkdir(parents=True, exist_ok=True)
    sys.path.insert(0, str(args.hermes_src))
    report = {
        "schema": "reliquary-host-startup-v1",
        "cases": [run_case(args, "empty_checkpoint", restart=False),
                  run_case(args, "verified_checkpoint_restart", restart=True)],
    }
    source_hashes = {"REL": sha256(args.rel), "PHY": sha256(args.phy)}
    verified_binary = sha256(args.binary)
    if any(case["input_owner_sha256"] != source_hashes or case["host_sha256"] != verified_binary
           for case in report["cases"]):
        raise RuntimeError("native host or source pair changed during the startup benchmark")
    encoded = json.dumps(report, indent=2) + "\n"
    (args.output / "host_startup.json").write_text(encoded, encoding="utf-8")
    print(encoded, end="")


if __name__ == "__main__":
    main()
