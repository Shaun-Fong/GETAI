#!/usr/bin/env python3
"""Decide which fork packages actually need a new build.

A scheduled package run must not rebuild a branch whose latest published
package already contains the current source commit.  The launcher itself is
versioned separately, so "latest" here means the newest package catalogue
entry for the same fork repository.
"""

from __future__ import annotations

import argparse
import json
from pathlib import Path
from typing import Any

OUTPUT_KEYS = {
    "foxhound": "fox_build",
    "arbor": "arbor_build",
    "revictory": "rev_build",
    "victory-amd": "vamd_build",
    "mandy": "mandy_build",
    "darner": "darner_build",
}


def version_key(value: str) -> tuple[int, ...]:
    parts = []
    for part in value.split("."):
        try:
            parts.append(int(part))
        except ValueError:
            return ()
    return tuple(parts)


def latest_package(
    packages: list[dict[str, Any]], package_id: str, owner: str, repo: str
) -> dict[str, Any] | None:
    matches = [
        entry
        for entry in packages
        if isinstance(entry, dict)
        and str(entry.get("id") or "").casefold() == package_id.casefold()
        and str(entry.get("owner") or "").casefold() == owner.casefold()
        and str(entry.get("repo") or "").casefold() == repo.casefold()
    ]
    if not matches:
        return None
    return max(
        matches,
        key=lambda entry: (
            str(entry.get("built_at") or ""),
            version_key(str(entry.get("version") or "")),
        ),
    )


def needs_build(
    packages: list[dict[str, Any]],
    package_id: str,
    owner: str,
    repo: str,
    sha: str,
    force: bool = False,
) -> bool:
    sha = sha.strip()
    if not sha:
        return False
    if force:
        return True
    latest = latest_package(packages, package_id, owner, repo)
    if latest is None:
        return True
    previous = str(latest.get("source_commit") or "").strip()
    return previous.casefold() != sha.casefold()


def parse_package(value: str) -> tuple[str, str, str, str]:
    parts = value.split("=", 2)
    if len(parts) != 3:
        raise argparse.ArgumentTypeError(
            "expected ID=OWNER/REPO=SHA (SHA may be empty)"
        )
    package_id, repository, sha = parts
    owner, separator, repo = repository.partition("/")
    if not package_id or not separator or not owner or not repo:
        raise argparse.ArgumentTypeError(
            f"invalid package source {value!r}; expected ID=OWNER/REPO=SHA"
        )
    return package_id, owner, repo, sha


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--force", action="store_true")
    parser.add_argument("--package", action="append", type=parse_package, default=[])
    args = parser.parse_args()

    packages: list[dict[str, Any]] = []
    if args.previous and args.previous.is_file():
        document = json.loads(args.previous.read_text(encoding="utf-8"))
        packages = document.get("packages") or []
        if not isinstance(packages, list):
            raise SystemExit("previous package catalogue has no package list")

    results: dict[str, bool] = {}
    for package_id, owner, repo, sha in args.package:
        if package_id not in OUTPUT_KEYS:
            raise SystemExit(f"unknown package id {package_id!r}")
        build = needs_build(packages, package_id, owner, repo, sha, args.force)
        results[package_id] = build
        latest = latest_package(packages, package_id, owner, repo)
        previous_sha = str((latest or {}).get("source_commit") or "") or "-"
        print(
            f"{package_id}: current={sha or '-'} latest={previous_sha[:12]} "
            f"build={'true' if build else 'false'}"
        )

    lines = [
        f"{OUTPUT_KEYS[package_id]}={'true' if results.get(package_id, False) else 'false'}"
        for package_id in OUTPUT_KEYS
    ]
    payload = "\n".join(lines) + "\n"
    if args.output:
        with args.output.open("a", encoding="utf-8") as handle:
            handle.write(payload)
    else:
        print(payload, end="")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
