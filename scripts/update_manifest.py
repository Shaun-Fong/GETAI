#!/usr/bin/env python3
"""Helpers for the Vic release catalogue (info.json)."""

from __future__ import annotations

import hashlib
import json
from datetime import datetime, timezone
from pathlib import Path
from typing import Any
from urllib.parse import quote

REPO = "Shaun-Fong/Vic"
RELEASE_PREFIX = f"https://github.com/{REPO}/releases/download"
SCHEMA = 1
PLATFORMS = (
    "windows-x86_64",
    "linux-x86_64",
    "macos-aarch64",
    "macos-x86_64",
)


def sha256_file(path: Path) -> str:
    digest = hashlib.sha256()
    with path.open("rb") as handle:
        for chunk in iter(lambda: handle.read(1024 * 1024), b""):
            digest.update(chunk)
    return digest.hexdigest()


def asset_url(tag: str, asset_name: str) -> str:
    if not tag.startswith("v"):
        raise ValueError(f"release tag must start with 'v': {tag!r}")
    return f"{RELEASE_PREFIX}/{tag}/{quote(asset_name)}"


def file_meta(path: Path) -> dict[str, Any]:
    if not path.is_file():
        raise FileNotFoundError(path)
    return {"sha256": sha256_file(path), "size": path.stat().st_size}


def build_launcher_entry(
    tag: str, version: str, assets: dict[str, Path]
) -> dict[str, Any]:
    files: dict[str, Any] = {}
    for platform in PLATFORMS:
        if platform not in assets:
            raise ValueError(f"missing launcher asset for {platform}")
        path = assets[platform]
        meta = file_meta(path)
        files[platform] = {"url": asset_url(tag, path.name), **meta}
    return {"version": version, "files": files}


def load_previous(path: Path) -> dict[str, Any]:
    if not path.is_file():
        return {}
    with path.open("r", encoding="utf-8") as handle:
        data = json.load(handle)
    if not isinstance(data, dict):
        raise ValueError(f"previous manifest is not an object: {path}")
    return data


def merge_packages(
    previous: list[dict[str, Any]], additions: list[dict[str, Any]]
) -> list[dict[str, Any]]:
    """Keep old catalogue entries, replacing an entry with the same id."""
    merged: dict[str, dict[str, Any]] = {}
    order: list[str] = []

    def add(entry: dict[str, Any], source: str) -> None:
        if not isinstance(entry, dict):
            raise ValueError(f"package entry from {source} is not an object")
        package_id = entry.get("id")
        if not isinstance(package_id, str) or not package_id.strip():
            raise ValueError(f"package entry from {source} is missing a valid id")
        if package_id not in merged:
            order.append(package_id)
        merged[package_id] = entry

    for entry in previous:
        add(entry, "previous manifest")
    for entry in additions:
        add(entry, "current release")

    return [merged[package_id] for package_id in order]


def make_manifest(
    *,
    version: str,
    tag: str,
    assets: dict[str, Path],
    announcement: str = "",
    previous_packages: list[dict[str, Any]] | None = None,
    packages: list[dict[str, Any]] | None = None,
) -> dict[str, Any]:
    return {
        "schema": SCHEMA,
        "release": version,
        "generated_at": datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "announcement": announcement.strip().lstrip("\ufeff"),
        "launcher": build_launcher_entry(tag, version, assets),
        "packages": merge_packages(previous_packages or [], packages or []),
    }


def write_manifest(path: Path, manifest: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        json.dump(manifest, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
