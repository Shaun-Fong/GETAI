#!/usr/bin/env python3
"""Helpers for the Vic release catalogue (info.json)."""

from __future__ import annotations

import hashlib
import json
import os
import re
import zipfile
from datetime import datetime, timezone
from pathlib import Path
from typing import Any
from urllib.parse import quote

REPO = "Shaun-Fong/GETAI"
RELEASE_PREFIX = f"https://github.com/{REPO}/releases/download"
SCHEMA = 2
CHANNELS = ("stable", "dev")
PACKAGE_VERSION_SUFFIX = re.compile(r"-dev\.\d+$")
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
    if tag not in {"dev", "stable"} and not tag.startswith(("v", "pkg-")):
        raise ValueError(
            f"release tag must be 'dev', 'stable', start with 'v' or 'pkg-': {tag!r}"
        )
    return f"{RELEASE_PREFIX}/{tag}/{quote(asset_name)}"


def file_meta(path: Path) -> dict[str, Any]:
    if not path.is_file():
        raise FileNotFoundError(path)
    return {"sha256": sha256_file(path), "size": path.stat().st_size}


def package_version(version: str) -> str:
    """Package versions mirror the release date but never the dev suffix.

    The launcher keeps the channel suffix (e.g. 2026.12.2.23-dev.1), while
    branch packages are addressed as stable-looking versions. The channel is
    already carried separately in each package entry.
    """
    return PACKAGE_VERSION_SUFFIX.sub("", version.strip())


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
    """Keep the history of every successfully built package version.

    Every dev build stamps all packages with that run's version number. The same
    source commit can still be rebuilt (for example when another fork changed
    or its spec was updated), and that build must remain available for rollback.
    Entries are therefore identified by package id, fork repository and version;
    only an exact duplicate build is collapsed.
    """
    merged: dict[tuple[str, str, str, str], dict[str, Any]] = {}

    def add(entry: dict[str, Any], source: str) -> None:
        if not isinstance(entry, dict):
            raise ValueError(f"package entry from {source} is not an object")
        package_id = entry.get("id")
        if not isinstance(package_id, str) or not package_id.strip():
            raise ValueError(f"package entry from {source} is missing a valid id")
        version = entry.get("version")
        if not isinstance(version, str) or not version.strip():
            raise ValueError(f"package {package_id} from {source} is missing a version")
        version = package_version(version)
        entry = {**entry, "version": version}
        owner = str(entry.get("owner") or "").strip().lower()
        repo = str(entry.get("repo") or "").strip().lower()
        identity = (package_id.strip(), owner, repo, version.strip())
        rank = (
            str(entry.get("built_at") or ""),
            str(entry.get("version") or ""),
        )
        current = merged.get(identity)
        if current is None or rank >= (
            str(current.get("built_at") or ""),
            str(current.get("version") or ""),
        ):
            merged[identity] = entry

    for entry in previous:
        add(entry, "previous manifest")
    for entry in additions:
        add(entry, "current release")

    return sorted(
        merged.values(),
        key=lambda entry: (
            str(entry.get("built_at") or ""),
            str(entry.get("id") or ""),
            str(entry.get("version") or ""),
        ),
        reverse=True,
    )

def ensure_launch_template(spec: dict[str, Any], asset_path: Path) -> None:
    """Put the version's launch template inside its own package archive."""
    if not asset_path.is_file() or not zipfile.is_zipfile(asset_path):
        return
    with zipfile.ZipFile(asset_path) as archive:
        if "vic.launch.json" in archive.namelist():
            return

    temporary = asset_path.with_name(asset_path.name + ".template-tmp")
    try:
        with zipfile.ZipFile(asset_path) as source, zipfile.ZipFile(
            temporary, "w", compression=zipfile.ZIP_DEFLATED
        ) as target:
            for info in source.infolist():
                target.writestr(info, source.read(info.filename))
            target.writestr(
                "vic.launch.json",
                json.dumps(spec["launch"], ensure_ascii=False, indent=2) + "\n",
            )
        os.replace(temporary, asset_path)
    finally:
        if temporary.exists():
            temporary.unlink()


def build_package_entry(
    spec: dict[str, Any],
    *,
    tag: str,
    version: str,
    channel: str,
    asset_path: Path,
    source_commit: str | None = None,
) -> dict[str, Any]:
    required = ("id", "name", "owner", "repo", "source_commit", "launch")
    missing = [key for key in required if not spec.get(key)]
    if missing:
        raise ValueError(f"package spec is missing: {', '.join(missing)}")
    if not asset_path.is_file():
        raise FileNotFoundError(asset_path)
    ensure_launch_template(spec, asset_path)
    package_id = str(spec["id"])
    if not all(character.isalnum() or character in "-_" for character in package_id):
        raise ValueError(f"unsafe package id: {package_id!r}")

    meta = file_meta(asset_path)
    built_at = (
        datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z")
    )
    owner = str(spec["owner"])
    repo = str(spec["repo"])
    return {
        "id": package_id,
        "name": str(spec["name"]),
        "owner": owner,
        "repo": repo,
        "source_url": str(
            spec.get("source_url", f"https://github.com/{owner}/{repo}")
        ),
        "source_commit": str(source_commit or spec["source_commit"]),
        "source_branch": str(spec.get("source_branch", "main")),
        "platform": str(spec.get("platform", "windows-x86_64")),
        "license": str(spec.get("license", "GPL-3.0-or-later")),
        "version": package_version(version),
        "channel": channel,
        # New builds stay hidden in Vic until a reviewer flips this flag.
        "reviewed": False,
        "built_at": built_at,
        "tags": [str(tag) for tag in spec.get("tags", [])],
        "asset": {
            "url": asset_url(tag, asset_path.name),
            **meta,
        },
        "launch": spec["launch"],
    }


def make_manifest(
    *,
    version: str,
    tag: str,
    channel: str,
    assets: dict[str, Path],
    announcement: str = "",
    previous_packages: list[dict[str, Any]] | None = None,
    packages: list[dict[str, Any]] | None = None,
    fingerprint: str = "",
    vic_commit: str = "",
) -> dict[str, Any]:
    if channel not in CHANNELS:
        raise ValueError(f"unknown channel: {channel!r}")
    manifest = {
        "schema": SCHEMA,
        "channel": channel,
        "release": version,
        "generated_at": datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z"),
        "announcement": announcement.strip().lstrip("\ufeff"),
        "launcher": build_launcher_entry(tag, version, assets),
        "packages": merge_packages(previous_packages or [], packages or []),
    }
    if fingerprint:
        manifest["build"] = {
            "fingerprint": fingerprint,
            "vic_commit": vic_commit,
        }
    return manifest


def write_manifest(path: Path, manifest: dict[str, Any]) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    with path.open("w", encoding="utf-8", newline="\n") as handle:
        json.dump(manifest, handle, ensure_ascii=False, indent=2)
        handle.write("\n")
