#!/usr/bin/env python3
"""Build the package catalogue published by the scheduled package workflow.

This is intentionally separate from scripts/release_info.py: the application
reads packages-info-dev/packages.json, so package builds must update that
asset without creating a launcher release.
"""

from __future__ import annotations

import argparse
import json
from datetime import datetime, timezone
from pathlib import Path

from update_manifest import build_package_entry, merge_packages


def parse_pair(value: str) -> tuple[str, Path]:
    name, separator, path = value.partition("=")
    if not separator or not name or not path:
        raise argparse.ArgumentTypeError("expected NAME=PATH")
    return name, Path(path)


def main() -> int:
    parser = argparse.ArgumentParser()
    parser.add_argument("--version", required=True)
    parser.add_argument("--tag", required=True)
    parser.add_argument("--channel", default="dev")
    parser.add_argument("--fingerprint", default="")
    parser.add_argument("--previous", type=Path)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--package", action="append", type=parse_pair, default=[])
    parser.add_argument("--source", action="append", default=[])
    args = parser.parse_args()

    previous: list[dict] = []
    if args.previous and args.previous.is_file():
        document = json.loads(args.previous.read_text(encoding="utf-8"))
        previous = document.get("packages") or []

    sources = {}
    for item in args.source:
        package_id, separator, commit = item.partition("=")
        if not separator or not package_id or not commit:
            raise SystemExit(f"invalid --source {item!r}")
        sources[package_id] = commit

    # Review trust follows a package branch, not an individual build. Once a
    # fork has been approved, its scheduled updates remain visible; a brand-new
    # branch still starts unreviewed.
    reviewed = {
        entry.get("id"): bool(entry.get("reviewed"))
        for entry in previous
        if isinstance(entry, dict)
    }

    additions = []
    for name, archive in args.package:
        spec = json.loads(Path(name).read_text(encoding="utf-8"))
        package_id = str(spec.get("id", ""))
        entry = build_package_entry(
            spec,
            tag=args.tag,
            version=args.version,
            channel=args.channel,
            asset_path=archive,
            source_commit=sources.get(package_id),
        )
        # New builds of an already-reviewed branch stay visible. A new branch
        # remains hidden until a reviewer approves its first build.
        entry["reviewed"] = reviewed.get(entry["id"], False)
        additions.append(entry)

    packages = merge_packages(previous, additions)
    generated_at = (
        datetime.now(timezone.utc)
        .replace(microsecond=0)
        .isoformat()
        .replace("+00:00", "Z")
    )
    document = {
        "schema": 2,
        "channel": args.channel,
        "generated_at": generated_at,
        "fingerprint": args.fingerprint,
        "packages": packages,
    }
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(
        json.dumps(document, ensure_ascii=False, indent=2) + "\n",
        encoding="utf-8",
    )
    print(
        f"wrote {args.output}: {len(packages)} package entries "
        f"({sum(1 for p in packages if p.get('reviewed'))} reviewed)"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
