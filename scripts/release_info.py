#!/usr/bin/env python3
"""Build the info.json catalogue for a Vic GitHub release."""

from __future__ import annotations

import argparse
import json
import re
from pathlib import Path

from update_manifest import (
    PLATFORMS,
    build_package_entry,
    load_previous,
    make_manifest,
    write_manifest,
)

VERSION_RE = re.compile(r"^\d{4}\.\d{1,2}\.\d{1,2}\.\d+(-dev\.\d+)?$")


def parse_asset(value: str) -> tuple[str, Path]:
    platform, separator, path = value.partition("=")
    if not separator or not platform or not path:
        raise argparse.ArgumentTypeError(
            f"asset must look like platform=path, got {value!r}"
        )
    return platform, Path(path)


def parse_package(value: str) -> tuple[Path, Path]:
    spec, separator, path = value.partition("=")
    if not separator or not spec or not path:
        raise argparse.ArgumentTypeError(
            f"package must look like spec.json=asset, got {value!r}"
        )
    return Path(spec), Path(path)


def parse_package_source(value: str) -> tuple[str, str]:
    package_id, separator, commit = value.partition("=")
    if not separator or not package_id or not commit:
        raise argparse.ArgumentTypeError(
            f"package source must look like id=commit, got {value!r}"
        )
    return package_id, commit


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
        "--channel",
        choices=("stable", "dev"),
        help="release channel; inferred from a -dev suffix when omitted",
    )
    parser.add_argument(
        "--package",
        action="append",
        default=[],
        type=parse_package,
        metavar="SPEC=ASSET",
        help="Victory package metadata JSON and its built executable/archive",
    )
    parser.add_argument(
        "--source-commit",
        default="",
        help="override the NVIDIA source commit",
    )
    parser.add_argument(
        "--package-source",
        action="append",
        default=[],
        type=parse_package_source,
        metavar="ID=COMMIT",
        help="override a package's built source commit (e.g. foxhound=<sha>)",
    )
    parser.add_argument(
        "--fingerprint",
        default="",
        help="build fingerprint used by the scheduled workflow to skip unchanged builds",
    )
    parser.add_argument(
        "--vic-commit",
        default="",
        help="Vic source commit recorded in the build metadata",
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
    is_dev = "-dev." in args.version
    channel = args.channel or ("dev" if is_dev else "stable")
    if channel == "dev" and not is_dev:
        parser.error("a dev release version must end with -dev.<n>")
    if channel == "stable" and is_dev:
        parser.error("a stable release cannot use a -dev version")
    expected_tags = ["dev", f"v{args.version}"] if channel == "dev" else [f"v{args.version}"]
    if args.tag not in expected_tags:
        parser.error(
            f"tag {args.tag!r} does not match channel (expected one of {expected_tags!r})"
        )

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

    source_overrides = dict(args.package_source)
    packages = []
    for spec_path, asset_path in args.package:
        try:
            spec = json.loads(spec_path.read_text(encoding="utf-8"))
            package_id = spec.get("id", "")
            override = source_overrides.get(package_id) or (
                args.source_commit or None if package_id == "nvidia" else None
            )
            packages.append(
                build_package_entry(
                    spec,
                    tag=args.tag,
                    version=args.version,
                    channel=channel,
                    asset_path=asset_path,
                    source_commit=override or spec["source_commit"],
                )
            )
        except (OSError, ValueError, json.JSONDecodeError) as error:
            parser.error(f"cannot build package {spec_path}: {error}")

    try:
        manifest = make_manifest(
            version=args.version,
            tag=args.tag,
            channel=channel,
            assets=assets,
            announcement=announcement,
            previous_packages=previous_packages,
            packages=packages,
            fingerprint=args.fingerprint,
            vic_commit=args.vic_commit,
        )
        write_manifest(args.output, manifest)
    except (OSError, ValueError) as error:
        parser.error(str(error))

    print(f"Wrote {args.output}")
    print(f"  channel: {manifest['channel']}")
    print(f"  release: {manifest['release']}")
    print(f"  announcement: {len(manifest['announcement'])} chars")
    print(f"  launcher files: {len(manifest['launcher']['files'])}")
    print(f"  catalogue packages: {len(manifest['packages'])}")
    for platform, entry in manifest["launcher"]["files"].items():
        print(f"    {platform}: {entry['size']} bytes, sha256={entry['sha256'][:12]}…")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
