"""Custody helpers for disposable REL performance samples."""

import hashlib
import json
import os
from pathlib import Path
import shutil


def sha256(path: Path) -> str:
    with path.open("rb") as source:
        return hashlib.file_digest(source, "sha256").hexdigest()


def stage_copy(source: Path, target: Path, expected: str) -> None:
    with source.open("rb") as reader, target.open("xb") as writer:
        shutil.copyfileobj(reader, writer, 1024 * 1024)
    if target.samefile(source) or sha256(target) != expected:
        raise RuntimeError(f"{target.name}: staged owner differs from its source")


def rel_checkpoint_slot(path: Path) -> Path:
    """Find only this disposable path's slot in the current Windows cache."""
    resolved = str(path.resolve(strict=True))
    if not resolved.startswith("\\\\?\\"):
        resolved = "\\\\?\\" + resolved
    identity = b"Reliquary owner-session checkpoint: REL"
    key = hashlib.sha256(identity + resolved.encode("utf-8", errors="surrogatepass")).hexdigest()
    root = Path(os.environ["LOCALAPPDATA"]).resolve(strict=True)
    return root / "reliquary-owner-checkpoints-v2" / f"{key}.rel-checkpoint"


def verified_owner_id(path: Path) -> str:
    value = json.loads(path.read_bytes())
    owner = value.get("owner", value)
    identifier = owner.get("owner_id")
    if not isinstance(identifier, str) or len(identifier) != 32:
        raise ValueError(f"verification manifest has no owner id: {path.name}")
    return identifier
