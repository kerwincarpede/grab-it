#!/usr/bin/env python3

import argparse
import json
import re
from datetime import datetime, timedelta, timezone
from pathlib import Path

VERSION_TAG = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")

DRAFT_LIFETIME = timedelta(days=1)


def version_key(release):
    match = VERSION_TAG.match(release.get("tag_name", ""))
    return tuple(int(part) for part in match.groups()) if match else None


def parse_version(version):
    return version_key({"tag_name": "v" + version.strip().removeprefix("v")})


def created(release):
    return datetime.fromisoformat(release["created_at"].replace("Z", "+00:00"))


def edge_title(releases, version, now):
    version = version.strip().removeprefix("v")
    key = parse_version(version)
    stable = max(
        (
            version_key(r)
            for r in releases
            if not r.get("draft") and not r.get("prerelease") and version_key(r)
        ),
        default=None,
    )
    earlier = [
        r
        for r in releases
        if version_key(r)
        and version_key(r) < key
        and (stable is None or version_key(r) > stable)
        and (
            r.get("prerelease") and not r.get("draft")
            or r.get("draft") and now - created(r) < DRAFT_LIFETIME
        )
    ]
    return f"{version}-rc-{len(earlier) + 1}"


def stale_drafts(releases, version, now):
    key = parse_version(version)
    return [
        r["id"]
        for r in releases
        if r.get("draft")
        and version_key(r)
        and version_key(r) < key
        and now - created(r) >= DRAFT_LIFETIME
    ]


def main():
    parser = argparse.ArgumentParser(description="Names Edge releases and finds abandoned drafts.")
    parser.add_argument("command", choices=["title", "stale-drafts"])
    parser.add_argument("--releases", required=True)
    parser.add_argument("--version", required=True)
    args = parser.parse_args()
    releases = json.loads(Path(args.releases).read_text())
    now = datetime.now(timezone.utc)
    if args.command == "title":
        print("name=" + edge_title(releases, args.version, now))
    else:
        for draft in stale_drafts(releases, args.version, now):
            print(draft)


if __name__ == "__main__":
    main()
