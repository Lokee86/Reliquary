#!/usr/bin/env python3
"""Package and smoke-test the installed standalone Reliquary release."""

from __future__ import annotations

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tarfile
import tempfile
import zipfile


ROOT = Path(__file__).resolve().parents[1]


def run(command: list[str], *, timeout: int = 90, stdin: str | None = None) -> str:
    result = subprocess.run(
        command,
        input=stdin,
        text=True,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        timeout=timeout,
        check=False,
    )
    if result.returncode:
        raise RuntimeError(
            f"Command failed ({result.returncode}): {command!r}\n"
            f"stdout: {result.stdout}\nstderr: {result.stderr}"
        )
    return result.stdout


def json_object(output: str, label: str) -> dict:
    try:
        value = json.loads(output)
    except json.JSONDecodeError as exc:
        raise RuntimeError(f"{label} did not return JSON: {output!r}") from exc
    if not isinstance(value, dict):
        raise RuntimeError(f"{label} did not return a JSON object")
    return value


def smoke(binary: Path, stage: Path) -> None:
    binary = binary.resolve()
    version = run([str(binary), "--version"]).strip()
    if not version.startswith("reliquary "):
        raise RuntimeError(f"Unexpected version output: {version!r}")

    owner = stage / "smoke-owner.rel"
    json_object(run([str(binary), "rel", "create", str(owner)]), "rel create")
    if not owner.is_file():
        raise RuntimeError("rel create reported success without creating the REL")
    json_object(run([str(binary), "rel", "info", str(owner)]), "rel info")

    request = {
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": "2025-03-26",
            "capabilities": {},
            "clientInfo": {"name": "reliquary-packaging-smoke", "version": "1"},
        },
    }
    list_tools = {"jsonrpc": "2.0", "id": 2, "method": "tools/list", "params": {}}
    messages = json.dumps(request) + "\n" + json.dumps(
        {"jsonrpc": "2.0", "method": "notifications/initialized"}
    ) + "\n" + json.dumps(list_tools) + "\n"
    output = run(
        [str(binary), "mcp", "--rel", str(owner), "--read-only"],
        timeout=30,
        stdin=messages,
    )
    responses = []
    for line in output.splitlines():
        try:
            item = json.loads(line)
        except json.JSONDecodeError as exc:
            raise RuntimeError(f"MCP stdout included a non-JSON line: {line!r}") from exc
        if isinstance(item, dict) and "id" in item:
            responses.append(item)
    by_id = {item.get("id"): item for item in responses}
    for request_id in (1, 2):
        if request_id not in by_id or "error" in by_id[request_id]:
            raise RuntimeError(f"MCP request {request_id} failed: {by_id.get(request_id)!r}")
    tools = by_id[2].get("result", {}).get("tools")
    if not isinstance(tools, list):
        raise RuntimeError("MCP tools/list returned no tools array")


def package(args: argparse.Namespace) -> None:
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"Release binary not found: {binary}")
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=True)
    suffix = ".zip" if "windows" in args.target else ".tar.gz"
    stem = f"reliquary-{args.version}-{args.target}"
    archive = output / f"{stem}{suffix}"

    with tempfile.TemporaryDirectory(prefix="reliquary-release-") as temporary:
        stage = Path(temporary) / "reliquary"
        stage.mkdir()
        executable = "reliquary.exe" if "windows" in args.target else "reliquary"
        staged_binary = stage / executable
        shutil.copy2(binary, staged_binary)
        if "windows" not in args.target:
            staged_binary.chmod(staged_binary.stat().st_mode | 0o111)
        shutil.copy2(ROOT / "README.md", stage / "QUICKSTART.md")
        shutil.copy2(ROOT / "LICENSE", stage / "LICENSE")
        source_archive = stage / f"reliquary-{args.revision}-source.tar.gz"
        run(
            [
                "git", "-C", str(ROOT), "archive", "--format=tar.gz",
                "--output", str(source_archive), args.revision,
            ]
        )
        (stage / "BUILD.txt").write_text(
            f"version={args.version}\ntarget={args.target}\n"
            f"source_revision={args.revision}\n"
            f"governance_revision={args.governance_revision}\n",
            encoding="utf-8",
        )
        if suffix == ".zip":
            with zipfile.ZipFile(archive, "w", compression=zipfile.ZIP_DEFLATED) as package_file:
                for path in sorted(stage.iterdir()):
                    package_file.write(path, f"reliquary/{path.name}")
        else:
            with tarfile.open(archive, "w:gz") as package_file:
                for path in sorted(stage.iterdir()):
                    package_file.add(path, arcname=f"reliquary/{path.name}")

    with tempfile.TemporaryDirectory(prefix="reliquary-unpacked-") as temporary:
        unpacked = Path(temporary)
        if suffix == ".zip":
            with zipfile.ZipFile(archive) as package_file:
                package_file.extractall(unpacked)
        else:
            with tarfile.open(archive, "r:gz") as package_file:
                package_file.extractall(unpacked)
        smoke(unpacked / "reliquary" / executable, unpacked / "reliquary")

    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (output / f"{archive.name}.sha256").write_text(
        f"{digest}  {archive.name}\n", encoding="ascii"
    )
    print(f"Packaged and smoke-tested {archive}")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    subparsers = parser.add_subparsers(dest="command", required=True)
    package_parser = subparsers.add_parser("package", help="package and smoke-test a built binary")
    package_parser.add_argument("--binary", required=True)
    package_parser.add_argument("--target", required=True)
    package_parser.add_argument("--version", required=True)
    package_parser.add_argument("--revision", required=True)
    package_parser.add_argument("--governance-revision", required=True)
    package_parser.add_argument("--output-dir", required=True)
    package_parser.set_defaults(handler=package)
    args = parser.parse_args()
    try:
        args.handler(args)
    except (OSError, RuntimeError, subprocess.SubprocessError) as exc:
        print(f"standalone release: {exc}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
