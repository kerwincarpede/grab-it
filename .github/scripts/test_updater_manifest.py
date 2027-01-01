import tempfile
import unittest
from pathlib import Path

import updater_manifest as manifest

BODY = """## Install

Download the installer.

## What's Changed
* feat: check for updates by @someone in https://github.com/o/r/pull/23
* fix(editor)!: keep the crop when undoing by @someone in https://github.com/o/r/pull/24
* ci: release manually by @someone in https://github.com/o/r/pull/17
* docs(readme): a new GIF by @someone in https://github.com/o/r/pull/22
* Build(linux): update dependencies by @someone in https://github.com/o/r/pull/25
* refactor: simplify asset lookup by @someone in https://github.com/o/r/pull/26
* style: format the release script by @someone in https://github.com/o/r/pull/27
* Browse captures in a library by @someone in https://github.com/o/r/pull/6

## New Contributors
* @someone made their first contribution in https://github.com/o/r/pull/1

**Full Changelog**: https://github.com/o/r/compare/v0.3.0...v0.4.0
"""


def release(version, body="", **extra):
    return {"id": version, "tag_name": f"v{version}", "body": body, **extra}


class ChangeItems(unittest.TestCase):
    def test_lists_what_users_see_without_prefixes_or_credits(self):
        self.assertEqual(
            manifest.change_items(BODY),
            [
                "Check for updates",
                "Keep the crop when undoing",
                "Browse captures in a library",
            ],
        )

    def test_a_body_without_changes_has_none(self):
        self.assertEqual(manifest.change_items(None), [])
        self.assertEqual(manifest.change_items("## Install\n* not a change"), [])

    def test_published_notes_keep_the_install_section_credits_and_changelog(self):
        notes = manifest.public_release_notes(BODY)
        self.assertEqual(notes, """## Install

Download the installer.

## What's Changed
* Check for updates by @someone in https://github.com/o/r/pull/23
* Keep the crop when undoing by @someone in https://github.com/o/r/pull/24
* Browse captures in a library by @someone in https://github.com/o/r/pull/6

## New Contributors
* @someone made their first contribution in https://github.com/o/r/pull/1

**Full Changelog**: https://github.com/o/r/compare/v0.3.0...v0.4.0
""")
        self.assertEqual(manifest.change_items(notes), manifest.change_items(BODY))

    def test_internal_only_release_has_no_changes_heading(self):
        footer = "**Full Changelog**: https://github.com/o/r/compare/v0.3.0...v0.4.0\n"
        notes = manifest.public_release_notes("## What's Changed\n* test: add coverage\n\n" + footer)
        self.assertEqual(notes, footer)

    def test_descriptive_labels_survive_when_reading_published_notes(self):
        body = "## What's Changed\n* FIX: OCR: Keep lines together\n"
        notes = manifest.public_release_notes(body)
        self.assertIn("* OCR: Keep lines together\n", notes)
        self.assertEqual(manifest.change_items(notes), ["OCR: Keep lines together"])


class Changes(unittest.TestCase):
    def test_newest_first_skipping_drafts_and_later_versions(self):
        history = [
            release("0.2.0", "## What's Changed\n* feat: two"),
            release("0.10.0", "## What's Changed\n* feat: ten"),
            release("0.3.0", "## What's Changed\n* feat: three"),
            release("0.3.1", draft=True),
        ]
        got = manifest.changes(release("0.4.0", BODY), history)
        self.assertEqual([c["version"] for c in got], ["0.4.0", "0.3.0", "0.2.0"])
        self.assertEqual(got[1]["items"], ["Three"])

    def test_counts_edge_prereleases(self):
        history = [
            release("0.3.0"),
            release("0.3.1", "## What's Changed\n* fix: one", prerelease=True),
            release("0.3.2", prerelease=True),
        ]
        got = manifest.changes(release("0.3.3"), history)
        self.assertEqual(
            [c["version"] for c in got], ["0.3.3", "0.3.2", "0.3.1", "0.3.0"]
        )
        self.assertEqual(got[2]["items"], ["One"])

    def test_skips_the_rolling_edge_release(self):
        edge = {"id": "edge", "tag_name": "edge", "body": "", "prerelease": True}
        got = manifest.changes(release("0.4.0"), [edge, release("0.3.0")])
        self.assertEqual([c["version"] for c in got], ["0.4.0", "0.3.0"])

    def test_lists_a_change_only_with_the_first_version_that_had_it(self):
        def body(*pulls):
            return "## What's Changed\n" + "".join(
                f"* fix: change {pull} by @someone in https://github.com/o/r/pull/{pull}\n" for pull in pulls
            )

        history = [release("0.3.2", body(2, 1)), release("0.3.1", manifest.public_release_notes(body(1)))]
        got = manifest.changes(release("0.3.3", body(3, 2, 1)), history)
        self.assertEqual(
            [(c["version"], c["items"]) for c in got],
            [("0.3.3", ["Change 3"]), ("0.3.2", ["Change 2"]), ("0.3.1", ["Change 1"])],
        )

    def test_keeps_changes_of_different_pull_requests_with_one_title(self):
        line = "* fix: Keep the crop by @someone in https://github.com/o/r/pull/"
        history = [release("0.3.1", f"## What's Changed\n{line}1\n")]
        got = manifest.changes(release("0.3.2", f"## What's Changed\n{line}2\n"), history)
        self.assertEqual([c["items"] for c in got], [["Keep the crop"], ["Keep the crop"]])

    def test_keeps_only_recent_versions(self):
        history = [release(f"0.1.{n}") for n in range(80)]
        got = manifest.changes(release("0.2.0"), history)
        self.assertEqual(manifest.HISTORY, 50)
        self.assertEqual(len(got), manifest.HISTORY)
        self.assertEqual(got[-1]["version"], "0.1.31")


RELEASE_PACKAGES = [
    "Grab-it_universal.app.tar.gz",
    "Grab-it_0.4.0_amd64.AppImage",
    "Grab-it_0.4.0_amd64.deb",
    "Grab-it-0.4.0-1.x86_64.rpm",
    "Grab-it_0.4.0_aarch64.AppImage",
    "Grab-it_0.4.0_arm64.deb",
    "Grab-it-0.4.0-1.aarch64.rpm",
    "Grab-it_0.4.0_x64-setup.exe",
    "Grab-it_0.4.0_x64_en-US.msi",
]


def platforms_for(names):
    with tempfile.TemporaryDirectory() as sigs:
        for name in names:
            Path(sigs, f"{name}.sig").write_text(f"sig {name}\n")
        return manifest.platforms(sigs, "https://dl")


class Platforms(unittest.TestCase):
    def test_maps_each_package_to_its_targets(self):
        found = platforms_for(RELEASE_PACKAGES)
        self.assertEqual(found["darwin-aarch64"], found["darwin-aarch64-app"])
        self.assertEqual(
            found["windows-x86_64"]["url"], "https://dl/Grab-it_0.4.0_x64-setup.exe"
        )
        self.assertEqual(
            found["windows-x86_64-msi"]["signature"], "sig Grab-it_0.4.0_x64_en-US.msi"
        )
        self.assertEqual(found["linux-x86_64"], found["linux-x86_64-appimage"])
        self.assertIn("linux-x86_64-deb", found)
        self.assertIn("linux-x86_64-rpm", found)
        self.assertTrue(set(manifest.REQUIRED) <= set(found))

    def test_lists_the_universal_mac_app_for_both_architectures(self):
        found = platforms_for(["Grab-it_universal.app.tar.gz"])
        universal = {
            "signature": "sig Grab-it_universal.app.tar.gz",
            "url": "https://dl/Grab-it_universal.app.tar.gz",
        }
        self.assertEqual(
            found,
            {
                "darwin-aarch64": universal,
                "darwin-aarch64-app": universal,
                "darwin-x86_64": universal,
                "darwin-x86_64-app": universal,
            },
        )

    def test_maps_arm64_linux_packages_to_aarch64(self):
        found = platforms_for(
            [
                "Grab-it_0.4.0_aarch64.AppImage",
                "Grab-it_0.4.0_arm64.deb",
                "Grab-it-0.4.0-1.aarch64.rpm",
            ]
        )
        self.assertEqual(
            sorted(found),
            [
                "linux-aarch64",
                "linux-aarch64-appimage",
                "linux-aarch64-deb",
                "linux-aarch64-rpm",
            ],
        )
        self.assertEqual(found["linux-aarch64"], found["linux-aarch64-appimage"])
        self.assertEqual(
            found["linux-aarch64-deb"]["url"], "https://dl/Grab-it_0.4.0_arm64.deb"
        )

    def test_requires_intel_macs_and_arm64_linux(self):
        self.assertIn("darwin-x86_64", manifest.REQUIRED)
        self.assertIn("linux-aarch64", manifest.REQUIRED)


if __name__ == "__main__":
    unittest.main()
