#!/usr/bin/env python3

import argparse
import json
import re
import sys
from pathlib import Path

VERSION_TAG = re.compile(r"^v(\d+)\.(\d+)\.(\d+)$")

EDGE_NOTE = "**Edge build.**"


class Refused(Exception):
    pass


def version_key(release):
    match = VERSION_TAG.match(release.get("tag_name", ""))
    return tuple(int(part) for part in match.groups()) if match else None


def stable(releases):
    published = [
        r
        for r in releases
        if not r.get("draft") and not r.get("prerelease") and version_key(r)
    ]
    return max(published, key=version_key, default=None)


def choose(releases, version=None):
    if version:
        tag = "v" + version.strip().removeprefix("v")
        matches = [r for r in releases if r.get("tag_name") == tag]
        if not matches:
            raise Refused(f"there is no release {tag}")
        if any(r.get("draft") for r in matches):
            raise Refused(f"{tag} is a draft, not a published Edge release")
        chosen = matches[0]
        if not version_key(chosen):
            raise Refused(f"{tag} is not a version")
    else:
        edge = [
            r
            for r in releases
            if r.get("prerelease") and not r.get("draft") and version_key(r)
        ]
        if not edge:
            raise Refused("there is no Edge release to promote")
        chosen = max(edge, key=version_key)

    current = stable(releases)
    if current and version_key(chosen) <= version_key(current):
        raise Refused(
            f"{chosen['tag_name']} is not newer than Stable "
            f"({current['tag_name']})"
        )
    return chosen


def stable_body(body):
    lines = (body or "").splitlines()
    kept = [line for line in lines if not line.strip().startswith(EDGE_NOTE)]
    text = "\n".join(kept).strip("\n")
    return text + "\n" if text else ""


def main():
    parser = argparse.ArgumentParser(description="Chooses the Edge release to promote to Stable, and prints its outputs.")
    parser.add_argument("--releases", required=True)
    parser.add_argument("--version", default="")
    parser.add_argument("--body", required=True)
    args = parser.parse_args()

    releases = json.loads(Path(args.releases).read_text())
    try:
        chosen = choose(releases, args.version)
    except Refused as refusal:
        sys.exit(f"Cannot promote: {refusal}.")
    Path(args.body).write_text(stable_body(chosen.get("body")))
    print(f"id={chosen['id']}")
    print(f"tag={chosen['tag_name']}")
    print(f"version={chosen['tag_name'].removeprefix('v')}")


if __name__ == "__main__":
    main()
