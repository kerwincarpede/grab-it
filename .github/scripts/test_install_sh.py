import json
import os
import shutil
import sqlite3
import subprocess
import tempfile
import unittest
from contextlib import closing
from pathlib import Path

INSTALL_SH = Path(__file__).resolve().parents[2] / "src/grab-it-docs/public/install.sh"
TOOLS = "awk cat chmod dd find grep head id mkdir mktemp mv od rm sed tail tr".split()
APP_ID = "com.kerwincarpede.grabit"


@unittest.skipUnless(shutil.which("sh"), "needs a POSIX shell")
class KeepsANewerCopy(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.bin = self.root / "bin"
        self.home = self.root / "home"
        self.bin.mkdir()
        self.data = self.home / ".local/share" / APP_ID
        self.data.mkdir(parents=True)
        for tool in TOOLS:
            (self.bin / tool).symlink_to(shutil.which(tool))
        self.fake("tar", "exit 9")
        self.fake("jq", 'case "$2" in *version*) echo 0.17.10 ;; *) echo https://example.invalid/package ;; esac')
        self.fake(
            "curl",
            'echo "$*" >> "$LOG"\nwhile [ $# -gt 1 ]; do [ "$1" = -o ] && out=$2; shift; done\n'
            'case "$1" in *latest.json) echo "{}" > "$out" ;; *) exit 22 ;; esac',
        )

    def fake(self, name, body):
        path = self.bin / name
        path.write_text(f"#!/bin/sh\n{body}\n")
        path.chmod(0o755)

    def run_installer(self, system):
        self.fake("uname", f'[ "$1" = -m ] && echo x86_64 || echo {system}')
        log = self.root / "log"
        log.write_text("")
        done = subprocess.run(
            [shutil.which("sh"), str(INSTALL_SH)],
            env={"PATH": str(self.bin), "HOME": str(self.home), "LOG": str(log), "TMPDIR": str(self.root)},
            capture_output=True,
            text=True,
            timeout=30,
        )
        return done, "example.invalid" in log.read_text()

    def assert_kept(self, system, version):
        done, downloaded = self.run_installer(system)
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn(f"Grab-it {version} is already installed", done.stdout)
        self.assertFalse(downloaded)

    def assert_goes_on(self, system):
        done, downloaded = self.run_installer(system)
        self.assertTrue(downloaded, done.stdout + done.stderr)

    def test_macos(self):
        self.fake("sysctl", "echo 0")
        for installed, kept in [("0.20.4", True), ("0.17.10", False), ("0.17.9", False), ("1.0.0", True)]:
            self.fake("defaults", f"echo {installed}")
            with self.subTest(installed):
                if kept:
                    self.assert_kept("Darwin", installed)
                else:
                    self.assert_goes_on("Darwin")
        self.fake("defaults", "exit 1")
        self.assert_goes_on("Darwin")

    def test_deb(self):
        self.fake("sudo", "exit 9")
        self.fake("apt-get", "exit 9")
        self.fake("dpkg", "exit 9")
        self.fake("dpkg-query", "echo installed 0.18.0")
        self.assert_kept("Linux", "0.18.0")
        self.fake("dpkg-query", "echo config-files 0.18.0")
        self.assert_goes_on("Linux")
        self.fake("dpkg-query", "exit 1")
        self.assert_goes_on("Linux")

    def test_rpm(self):
        self.fake("sudo", "exit 9")
        self.fake("dnf", "exit 9")
        self.fake("rpm", "echo 0.18.0")
        self.assert_kept("Linux", "0.18.0")
        self.fake("rpm", "echo package grab-it is not installed; exit 1")
        self.assert_goes_on("Linux")

    def appimage(self):
        path = self.home / ".local/bin/Grab-it.AppImage"
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text("app")
        return path

    def test_appimage_by_the_version_it_wrote(self):
        (self.data / "version").write_text("0.23.0\n")
        self.assert_goes_on("Linux")
        self.appimage()
        self.assert_kept("Linux", "0.23.0")
        (self.data / "version").write_text("0.17.1\n")
        self.assert_goes_on("Linux")

    def test_appimage_by_its_library_when_it_wrote_no_version(self):
        self.appimage()
        self.assert_goes_on("Linux")
        for library, kept in [(6, None), (7, "0.20.3"), (9, "0.20.4")]:
            with closing(sqlite3.connect(self.data / "library.db")) as db:
                db.execute("CREATE TABLE IF NOT EXISTS shots (id)")
                db.execute(f"PRAGMA user_version = {library}")
                db.commit()
            with self.subTest(library):
                if kept:
                    self.assert_kept("Linux", kept)
                else:
                    self.assert_goes_on("Linux")


if __name__ == "__main__":
    unittest.main()
