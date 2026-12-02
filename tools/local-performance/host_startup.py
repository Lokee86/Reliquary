"""Measure cold native-host startup through the first ordinary REL response.

Each case gets fresh copies of the same verified REL/PHY pair and a separate
Hermes profile. The restart case primes and verifies the native REL checkpoint
before measuring its restart. Reports contain timings, counters, and hashes;
they never contain owner content or the generated service credential.
"""

import argparse
import ctypes
from ctypes import wintypes
import hashlib
import json
import os
from pathlib import Path
import secrets
import shutil
import sys
import time
from uuid import UUID

from process_counters import collect_process_counters


SESSION = "local-performance-host"


def sha256(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as source:
        for block in iter(lambda: source.read(1024 * 1024), b""):
            digest.update(block)
    return digest.hexdigest()


def verified_owner_id(path: Path) -> str:
    value = json.loads(path.read_bytes())
    owner = value.get("owner", value)
    identifier = owner.get("owner_id")
    if not isinstance(identifier, str) or len(identifier) != 32:
        raise ValueError(f"verification manifest has no owner id: {path.name}")
    return identifier


def local_app_data() -> Path:
    if os.name != "nt":
        raise OSError("native host startup benchmark requires Windows")
    guid = UUID("f1b32785-6fba-4fcf-9d55-7b8e7f157091")
    folder_id = (ctypes.c_ubyte * 16).from_buffer_copy(guid.bytes_le)
    result = ctypes.c_wchar_p()
    lookup = ctypes.windll.shell32.SHGetKnownFolderPath
    lookup.argtypes = [ctypes.c_void_p, wintypes.DWORD, wintypes.HANDLE,
                       ctypes.POINTER(ctypes.c_wchar_p)]
    lookup.restype = ctypes.c_long
    code = lookup(ctypes.byref(folder_id), 0, None, ctypes.byref(result))
    if code != 0:
        raise OSError(f"LocalAppData lookup failed with HRESULT {code:#x}")
    try:
        return Path(result.value)
    finally:
        free = ctypes.windll.ole32.CoTaskMemFree
        free.argtypes = [ctypes.c_void_p]
        free.restype = None
        free(result)


def checkpoint_path(rel_path: Path) -> Path:
    rel_path = rel_path.resolve(strict=True)
    key = hashlib.sha256(b"Reliquary owner-session checkpoint: REL" +
                         str(rel_path).encode("utf-8", errors="surrogatepass")).hexdigest()
    return local_app_data() / "reliquary-owner-checkpoints" / f"{key}.rel-checkpoint"


def checkpoint_receipt(path: Path) -> dict:
    info = path.stat()
    with path.open("rb") as source:
        magic = source.read(8)
    if magic != b"RELCP003" or info.st_size < 64:
        raise ValueError("native REL checkpoint did not pass format verification")
    return {"format": magic.decode("ascii"), "sha256": sha256(path), "bytes": info.st_size}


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


def start_and_read(settings, token, expected, *, sample_counters=True):
    from reliquary_hermes.client import HostClient

    host = HostClient(settings.state_dir, settings.profile_id, settings.principal_id,
                      token, binary=settings.binary)
    marks = {}
    process = None
    started = time.perf_counter_ns()
    try:
        host._launch()
        launched = time.perf_counter_ns()
        process = host._process
        if process is None or process.poll() is not None:
            raise RuntimeError("native host process exited during launch")
        marks["process_launch"] = {
            "elapsed_ns": launched - started,
            "process": collect_process_counters(process.pid) if sample_counters else {},
        }
        binding = host.attach(SESSION)
        attached = time.perf_counter_ns()
        if (binding.rel_id, binding.user_id) != (expected["REL"], expected["PHY"]):
            raise RuntimeError("signed host attach returned unexpected owner identities")
        topology = host.read_dashboard_topology(SESSION)
        rows = {row["owner_kind"]: row for row in topology["owners"]}
        rel = rows.get("REL")
        phy = rows.get("PHY")
        if (rel is None or rel["owner_id"] != expected["REL"] or
                phy is None or phy["owner_id"] != expected["PHY"]):
            raise RuntimeError("signed topology did not expose the verified owner pair")
        marks["signed_attach"] = {
            "elapsed_ns": attached - started,
            "process": collect_process_counters(process.pid) if sample_counters else {},
        }
        response = dashboard(host, settings, binding, rel, "ui.memory_list",
                             {"filters": {}, "limit": 20})
        finished = time.perf_counter_ns()
        if response.get("status") != "ok" or not isinstance(response.get("result"), dict):
            raise RuntimeError("native gateway returned no successful REL-backed response")
        result = response["result"]
        if not isinstance(result.get("items"), list):
            raise RuntimeError("REL memory-list response failed its ordinary response shape")
        marks["first_rel_response"] = {
            "elapsed_ns": finished - started,
            "process": collect_process_counters(process.pid) if sample_counters else {},
            "response_item_count": len(result["items"]),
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
    shutil.copyfile(args.rel, rel_copy)
    shutil.copyfile(args.phy, phy_copy)
    before = {"REL": sha256(rel_copy), "PHY": sha256(phy_copy)}
    if before != {"REL": sha256(args.rel), "PHY": sha256(args.phy)}:
        raise RuntimeError("staged owner pair differs from the supplied pair")
    expected = {"REL": verified_owner_id(args.rel_verify),
                "PHY": verified_owner_id(args.phy_verify)}
    slot = checkpoint_path(rel_copy)
    if slot.exists():
        raise FileExistsError("a checkpoint already exists for this disposable owner path")
    profile_id = f"perf-{case.replace('_', '-')}-profile"
    principal_id = f"perf-{case.replace('_', '-')}-principal"
    from reliquary_hermes.settings import Settings

    configure_profile(profile, args.binary, rel_copy, phy_copy, profile_id, principal_id)
    settings = Settings(profile / "reliquary", profile_id, principal_id, args.binary)
    token = secrets.token_hex(32)
    primed_checkpoint = None
    checkpoint = None
    if restart:
        primer, _, _ = start_and_read(settings, token, expected)
        stop_gracefully(primer, settings.state_dir)
        primed_checkpoint = checkpoint_receipt(slot)

    host, timings, _ = start_and_read(settings, token, expected)
    if restart:
        checkpoint = checkpoint_receipt(slot)
        if checkpoint != primed_checkpoint:
            stop_gracefully(host, settings.state_dir)
            raise RuntimeError("verified checkpoint changed during a read-only startup")
    stop_gracefully(host, settings.state_dir)
    if {"REL": sha256(rel_copy), "PHY": sha256(phy_copy)} != before:
        raise RuntimeError("read-only startup changed staged owner bytes")
    return {
        "case": case,
        "host_sha256": sha256(args.binary),
        "input_owner_sha256": before,
        "milestones": timings,
        "checkpoint": checkpoint,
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
    encoded = json.dumps(report, indent=2) + "\n"
    (args.output / "host_startup.json").write_text(encoded, encoding="utf-8")
    print(encoded, end="")


if __name__ == "__main__":
    main()
