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
TOOLS = "awk cat chmod cp dd find grep head id mkdir mktemp mv od rm sed tail tr".split()
APP_ID = "com.kerwincarpede.grabit"


class Sandbox(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name)
        self.bin = self.root / "bin"
        self.home = self.root / "home"
        self.bin.mkdir()
        self.data = self.home / ".local/share" / APP_ID
        self.data.mkdir(parents=True)
        self.applications = self.root / "Applications"
        self.applications.mkdir()
        script = INSTALL_SH.read_text()
        self.assertIn("/Applications", script)
        self.script = self.root / "install.sh"
        script = script.replace("/Applications", str(self.applications)).replace("QUIT_SECONDS=600", "QUIT_SECONDS=60")
        self.script.write_text(script)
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
        path.unlink(missing_ok=True)
        path.write_text(f"#!/bin/sh\n{body}\n")
        path.chmod(0o755)

    def run_installer(self, system):
        self.fake("uname", f'[ "$1" = -m ] && echo x86_64 || echo {system}')
        log = self.root / "log"
        log.write_text("")
        done = subprocess.run(
            [shutil.which("sh"), str(self.script)],
            env={"PATH": str(self.bin), "HOME": str(self.home), "LOG": str(log), "TMPDIR": str(self.root)},
            capture_output=True,
            text=True,
            timeout=30,
        )
        return done, "example.invalid" in log.read_text()


@unittest.skipUnless(shutil.which("sh"), "needs a POSIX shell")
class KeepsANewerCopy(Sandbox):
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


@unittest.skipUnless(shutil.which("sh"), "needs a POSIX shell")
class InstallsSafely(Sandbox):
    def setUp(self):
        super().setUp()
        self.fake(
            "curl",
            'echo "$*" >> "$LOG"\nwhile [ $# -gt 1 ]; do [ "$1" = -o ] && out=$2; shift; done\necho new > "$out"',
        )
        self.fake("sudo", '"$@"')
        self.fake("id", "echo 1000")

    def files(self, folder):
        return sorted(path.name for path in folder.iterdir())

    def calls(self):
        return (self.root / "log").read_text()

    def old_appimage(self):
        path = self.home / ".local/bin/Grab-it.AppImage"
        path.parent.mkdir(parents=True)
        path.write_text("old")
        return path

    def test_an_appimage_is_replaced_only_by_a_whole_copy(self):
        path = self.old_appimage()
        self.fake("cp", 'printf cut > "$2"; exit 1')
        self.fake("mv", 'rm -f "$3"; printf cut > "$3"; exit 1')
        done, _ = self.run_installer("Linux")
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual(path.read_text(), "old")
        self.assertEqual(self.files(path.parent), ["Grab-it.AppImage"])

    def test_an_appimage_is_updated(self):
        path = self.old_appimage()
        done, _ = self.run_installer("Linux")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(path.read_text(), "new\n")
        self.assertTrue(os.access(path, os.X_OK))
        self.assertEqual(self.files(path.parent), ["Grab-it.AppImage"])

    def test_deb_with_a_dead_package_source(self):
        self.fake("dpkg", "exit 9")
        self.fake("dpkg-query", "exit 1")
        self.fake("dpkg-deb", "exit 0")
        self.fake("apt-get", 'echo "apt-get $*" >> "$LOG"\n[ "$1" != update ] || exit 100')
        done, _ = self.run_installer("Linux")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("apt-get install -y", self.calls())
        self.assertIn("Grab-it 0.17.10 is installed", done.stdout)
        self.fake("apt-get", "exit 100")
        done, _ = self.run_installer("Linux")
        self.assertNotEqual(done.returncode, 0)
        self.assertNotIn("is installed", done.stdout)

    def test_dnf_with_a_dead_package_source(self):
        self.fake("rpm", "exit 1")
        self.fake("dnf", 'case "$*" in *"*.skip_if_unavailable=1"*) exit 0 ;; esac; exit 1')
        done, _ = self.run_installer("Linux")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.fake("dnf", "exit 1")
        done, _ = self.run_installer("Linux")
        self.assertNotEqual(done.returncode, 0)

    def test_zypper_with_a_dead_package_source(self):
        self.fake("rpm", "exit 1")
        for code, works in [(0, True), (106, True), (4, False), (104, False)]:
            self.fake("zypper", f"exit {code}")
            with self.subTest(code):
                done, _ = self.run_installer("Linux")
                self.assertEqual(done.returncode == 0, works, done.stdout + done.stderr)

    def mac(self, seconds_to_quit):
        app = self.applications / "Grab-it.app"
        (app / "Contents/MacOS").mkdir(parents=True)
        (app / "version").write_text("old\n")
        running = self.root / "running"
        running.write_text("x" * seconds_to_quit)
        self.fake("sysctl", "echo 0")
        self.fake("defaults", "echo 0.17.1")
        self.fake("tar", 'mkdir "$4/Grab-it.app"; echo new > "$4/Grab-it.app/version"')
        self.fake("pgrep", f'[ -s "{running}" ]')
        self.fake("sleep", f'read -r left < "{running}"; printf %s "${{left#x}}" > "{running}"; [ -e "{app}/version" ] || echo too early >> "$LOG"')
        self.fake("osascript", f'echo quit >> "$LOG"; cat "{app}/version" >> "$LOG"')
        self.fake("xattr", "exit 0")
        self.fake("open", 'echo opened >> "$LOG"')
        return app, running

    def test_macos_waits_until_grab_it_has_quit(self):
        app, running = self.mac(seconds_to_quit=40)
        self.fake("mv", f'case "$2" in */Grab-it.app) [ ! -s "{running}" ] || echo too early >> "$LOG" ;; esac\n'
                        f'{shutil.which("mv")} "$@"')
        done, _ = self.run_installer("Darwin")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertIn("quit\nold\n", self.calls())
        self.assertNotIn("too early", self.calls())
        self.assertIn("opened", self.calls())
        self.assertEqual((app / "version").read_text(), "new\n")
        self.assertEqual(self.files(self.applications), ["Grab-it.app"])

    def test_macos_keeps_a_grab_it_that_does_not_quit(self):
        app, _ = self.mac(seconds_to_quit=0)
        self.fake("pgrep", "exit 0")
        self.fake("sleep", "exit 0")
        done, _ = self.run_installer("Darwin")
        self.assertNotEqual(done.returncode, 0)
        self.assertIn("still open", done.stderr)
        self.assertNotIn("opened", self.calls())
        self.assertEqual((app / "version").read_text(), "old\n")
        self.assertEqual(self.files(self.applications), ["Grab-it.app"])

    def test_macos_keeps_the_old_app_when_the_disk_is_full(self):
        app, _ = self.mac(seconds_to_quit=0)
        self.fake("mv", 'mkdir -p "$2"; exit 1')
        done, _ = self.run_installer("Darwin")
        self.assertNotEqual(done.returncode, 0)
        self.assertEqual((app / "version").read_text(), "old\n")
        self.assertEqual(self.files(self.applications), ["Grab-it.app"])


if __name__ == "__main__":
    unittest.main()
