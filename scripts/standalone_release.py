#!/usr/bin/env python3
"""Package and smoke-test the installed standalone Reliquary release."""

from __future__ import annotations

import argparse
import asyncio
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


def run(command: list[str], *, timeout: int = 90) -> str:
    result = subprocess.run(
        command,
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


def smoke(binary: Path, stage: Path, package_version: str) -> None:
    binary = binary.resolve()
    version = json_object(run([str(binary), "--version"]), "reliquary --version")
    if version.get("name") != "reliquary" or not isinstance(version.get("version"), str):
        raise RuntimeError("Unexpected Reliquary version output")
    if not package_version.startswith("manual-") and package_version != f"v{version['version']}":
        raise RuntimeError("Release tag and binary version differ")

    owner = stage / "smoke-owner.rel"
    json_object(run([str(binary), "rel", "create", str(owner)]), "rel create")
    if not owner.is_file():
        raise RuntimeError("rel create reported success without creating the REL")
    json_object(run([str(binary), "rel", "info", str(owner)]), "rel info")
    asyncio.run(smoke_mcp(binary, owner, version["version"], read_only=True))
    asyncio.run(smoke_mcp(binary, owner, version["version"], read_only=False))

async def smoke_mcp(binary: Path, owner: Path, version: str, *, read_only: bool) -> None:
    args = [str(binary), "mcp", "--rel", str(owner)]
    if read_only:
        args.append("--read-only")
    child = await asyncio.create_subprocess_exec(
        *args,
        stdin=asyncio.subprocess.PIPE, stdout=asyncio.subprocess.PIPE,
    )

    async def send(method: str, request_id: int | None = None, params: dict | None = None) -> None:
        message = {"jsonrpc": "2.0", "method": method}
        if request_id is not None:
            message["id"] = request_id
        if params is not None:
            message["params"] = params
        child.stdin.write((json.dumps(message) + "\n").encode())
        await child.stdin.drain()

    async def receive(request_id: int) -> dict:
        async with asyncio.timeout(15):
            while line := await child.stdout.readline():
                response = json_object(line.decode(), "MCP stdout")
                if response.get("id") == request_id:
                    if isinstance(response.get("result"), dict):
                        return response["result"]
                    raise RuntimeError(f"MCP request {request_id} failed")
        raise RuntimeError(f"MCP closed before response {request_id}")

    try:
        await send("initialize", 1, {
            "protocolVersion": "2025-06-18",
            "capabilities": {},
            "clientInfo": {"name": "reliquary-packaging-smoke", "version": "1"},
        })
        initial = await receive(1)
        if initial.get("serverInfo", {}).get("version") != version:
            raise RuntimeError("MCP and CLI versions differ")
        await send("notifications/initialized")
        await send("tools/list", 2, {})
        tools = (await receive(2)).get("tools", [])
        expected = {"memory_context_retrieval", "archive_read", "echo_read", "memory_read",
                    "memory_traverse", "lookup_anchors"}
        if not read_only:
            expected |= {"create_memory", "pin_anchor", "modify_anchor", "delete_anchor"}
        if {tool.get("name") for tool in tools} != expected:
            raise RuntimeError("MCP tool list differs from the standalone contract")
    finally:
        child.stdin.close()
        try:
            await asyncio.wait_for(child.wait(), timeout=10)
        except TimeoutError:
            child.kill()
            await child.wait()


def package(args: argparse.Namespace) -> None:
    binary = Path(args.binary).resolve()
    if not binary.is_file():
        raise RuntimeError(f"Release binary not found: {binary}")
    output = Path(args.output_dir).resolve()
    output.mkdir(parents=True, exist_ok=True)
    suffix = ".zip" if "windows" in args.target else ".tar.gz"
    stem = f"reliquary-{args.version}-{args.target}"
    archive = output / f"{stem}{suffix}"

    with tempfile.TemporaryDirectory(dir=output, prefix="reliquary-release-") as temporary:
        stage = Path(temporary) / "reliquary"
        stage.mkdir()
        executable = "reliquary.exe" if "windows" in args.target else "reliquary"
        staged_binary = stage / executable
        shutil.copy2(binary, staged_binary)
        if "windows" not in args.target:
            staged_binary.chmod(staged_binary.stat().st_mode | 0o111)
        shutil.copy2(ROOT / "LICENSE", stage / "LICENSE")
        (stage / "QUICKSTART.md").write_text(
            "# Standalone Reliquary\n\n"
            "Run `reliquary setup` using the executable in this folder. "
            "Choose an existing REL or create a workspace for your next project. "
            "Setup prints the configuration for your MCP client.\n\n"
            f"[Standalone operator guide](https://github.com/Lokee86/Reliquary/blob/{args.revision}/docs/operator-workflow.md#connect-a-standalone-mcp-client)\n",
            encoding="utf-8",
        )
        (stage / "BUILD.txt").write_text(
            f"version={args.version}\ntarget={args.target}\n"
            f"source_revision={args.revision}\n"
            f"source=https://github.com/Lokee86/Reliquary/archive/{args.revision}.tar.gz\n"
            f"governance_revision={args.governance_revision}\n"
            f"toolchain={run(['rustc', '--version']).strip()}\n",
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

    with tempfile.TemporaryDirectory(dir=output, prefix="reliquary-unpacked-") as temporary:
        unpacked = Path(temporary)
        if suffix == ".zip":
            with zipfile.ZipFile(archive) as package_file:
                package_file.extractall(unpacked)
        else:
            with tarfile.open(archive, "r:gz") as package_file:
                package_file.extractall(unpacked, filter="data")
        smoke(unpacked / "reliquary" / executable, unpacked / "reliquary", args.version)

    digest = hashlib.sha256(archive.read_bytes()).hexdigest()
    (output / f"{archive.name}.sha256").write_text(
        f"{digest}  {archive.name}\n", encoding="ascii", newline="\n"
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
