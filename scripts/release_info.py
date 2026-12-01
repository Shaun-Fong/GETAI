#!/usr/bin/env python3
"""Build the info.json catalogue for a Vic GitHub release."""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

from update_manifest import (
    PLATFORMS,
    load_previous,
    make_manifest,
    write_manifest,
)

VERSION_RE = re.compile(r"^\d{4}\.\d{1,2}\.\d{1,2}\.\d+$")


def parse_asset(value: str) -> tuple[str, Path]:
    platform, separator, path = value.partition("=")
    if not separator or not platform or not path:
        raise argparse.ArgumentTypeError(
            f"asset must look like platform=path, got {value!r}"
        )
    return platform, Path(path)


def build_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--version", required=True, help="release version, e.g. 2026.12.1.0")
    parser.add_argument("--tag", required=True, help="GitHub tag, e.g. v2026.12.1.0")
    parser.add_argument(
        "--asset",
        action="append",
        default=[],
        type=parse_asset,
        metavar="PLATFORM=PATH",
        help="launcher asset; provide all four platforms",
    )
    parser.add_argument(
        "--announcement",
        default="",
        help="announcement text shown by the launcher; empty means no popup",
    )
    parser.add_argument(
        "--announcement-file",
        type=Path,
        help="read announcement text from this UTF-8 file",
    )
    parser.add_argument(
        "--previous",
        type=Path,
        default=Path("previous/info.json"),
        help="previous release's info.json; cross-release packages are preserved",
    )
    parser.add_argument(
        "--output",
        type=Path,
        default=Path("dist/info.json"),
        help="output manifest path",
    )
    return parser


def main() -> int:
    parser = build_parser()
    args = parser.parse_args()

    if not VERSION_RE.match(args.version):
        parser.error(f"invalid release version: {args.version!r}")
    expected_tag = f"v{args.version}"
    if args.tag != expected_tag:
        parser.error(f"tag {args.tag!r} does not match version (expected {expected_tag!r})")

    assets = dict(args.asset)
    missing = [platform for platform in PLATFORMS if platform not in assets]
    unknown = sorted(set(assets) - set(PLATFORMS))
    if missing:
        parser.error(f"missing assets for: {', '.join(missing)}")
    if unknown:
        parser.error(f"unexpected launcher platform(s): {', '.join(unknown)}")

    if args.announcement and args.announcement_file:
        parser.error("use either --announcement or --announcement-file, not both")

    announcement = args.announcement
    if args.announcement_file:
        try:
            announcement = args.announcement_file.read_text(encoding="utf-8-sig")
        except OSError as error:
            parser.error(f"cannot read announcement file: {error}")

    previous = load_previous(args.previous)
    previous_packages = previous.get("packages", [])
    if not isinstance(previous_packages, list):
        parser.error(f"previous packages is not a list: {args.previous}")

    try:
        manifest = make_manifest(
            version=args.version,
            tag=args.tag,
            assets=assets,
            announcement=announcement,
            previous_packages=previous_packages,
        )
        write_manifest(args.output, manifest)
    except (OSError, ValueError) as error:
        parser.error(str(error))

    print(f"Wrote {args.output}")
    print(f"  release: {manifest['release']}")
    print(f"  announcement: {len(manifest['announcement'])} chars")
    print(f"  launcher files: {len(manifest['launcher']['files'])}")
    print(f"  catalogue packages: {len(manifest['packages'])}")
    for platform, entry in manifest["launcher"]["files"].items():
        print(f"    {platform}: {entry['size']} bytes, sha256={entry['sha256'][:12]}…")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
