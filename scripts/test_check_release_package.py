"""Run: python3 -I scripts/test_check_release_package.py

Lays out a runtime the way scripts/bundle-hermes-runtime*.{sh,ps1} do, then
runs scripts/check-release-package.py on it: once in the way that must pass,
then once per defect that must fail.
"""

import platform as host_platform
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
CHECK = HERE / "check-release-package.py"
PINNED = next(
    line.split("=", 1)[1]
    for line in (HERE / "hermes-runtime-pins.env").read_text().splitlines()
    if line.startswith("HERMES_PYTHON_VERSION=")
)


def run(*args):
    done = subprocess.run([sys.executable, "-I", str(CHECK), *args], capture_output=True, text=True)
    return done.returncode, done.stdout + done.stderr


class Check(unittest.TestCase):
    def setUp(self):
        self.tmp = Path(tempfile.mkdtemp(prefix="check-release-"))
        self.addCleanup(shutil.rmtree, self.tmp, True)
        self.pins = self.tmp / "pins.env"
        self.pins.write_text(f"HERMES_PYTHON_VERSION={self.pinned()}\nHERMES_UV_VERSION=0.0.0\n")

    @staticmethod
    def pinned():
        """The repository's pin; on Windows, where a shell stub cannot run, the
        version of the interpreter this test copies in as the runtime's."""
        return host_platform.python_version() if sys.platform == "win32" else PINNED

    def layout(self, platform, version=None):
        version = version or self.pinned()
        """A runtime whose interpreter is a stub that answers with `version`
        (on the platform of the host) or whose headers say it (elsewhere)."""
        windows = platform == "windows"
        root = self.tmp / f"hermes-{platform}"
        (root / "hermes-agent").mkdir(parents=True)
        (root / "hermes-agent" / "pyproject.toml").write_text("[project]\n")
        (root / "bin").mkdir()
        launcher = root / "bin" / ("hermes.exe" if windows else "hermes")
        launcher.write_text("#!/bin/sh\n")
        launcher.chmod(0o755)
        current = root / "python" / "current"
        python = current / ("python.exe" if windows else "bin/python3.11")
        python.parent.mkdir(parents=True)
        if sys.platform == "win32" and windows and version == self.pinned():
            shutil.copy(sys.executable, python)
        else:
            python.write_text(f"#!/bin/sh\necho {version}\n")
            python.chmod(0o755)
        include = current / "include"
        include.mkdir()
        (include / "patchlevel.h").write_text(f'#define PY_VERSION "{version}"\n')
        return root

    def check(self, platform, root, *extra):
        return run("--platform", platform, "--runtime", str(root), "--pins", str(self.pins), *extra)

    def test_a_complete_runtime_passes_on_both_platforms(self):
        for platform in ("macos", "windows"):
            sidecar = self.tmp / f"june-api-{platform}"
            sidecar.write_bytes(b"\x7fELF")
            code, out = self.check(platform, self.layout(platform), "--sidecar", str(sidecar), "--scan", str(self.tmp / f"hermes-{platform}"))
            self.assertEqual(code, 0, out)

    def test_python_missing_where_python_of_looks(self):
        for platform, rel in (("macos", "bin/python3.11"), ("windows", "python.exe")):
            root = self.layout(platform)
            (root / "python" / "current" / rel).unlink()
            code, out = self.check(platform, root)
            self.assertEqual(code, 1, out)
            self.assertIn("python_of", out)

    def test_launcher_missing(self):
        for platform, name in (("macos", "hermes"), ("windows", "hermes.exe")):
            root = self.layout(platform)
            (root / "bin" / name).unlink()
            code, out = self.check(platform, root)
            self.assertEqual(code, 1, out)
            self.assertIn("launcher is missing", out)

    def test_wrong_python_version(self):
        if sys.platform == "win32":
            # The interpreter is the real one: pin another version.
            self.pins.write_text("HERMES_PYTHON_VERSION=3.11.0\nHERMES_UV_VERSION=0.0.0\n")
            code, out = self.check("windows", self.layout("windows"))
            self.assertEqual(code, 1, out)
            self.assertIn("pins 3.11.0", out)
            return
        for platform in ("macos", "windows"):
            code, out = self.check(platform, self.layout(platform, "3.11.16"))
            self.assertEqual(code, 1, out)
            self.assertIn(f"pins {PINNED}", out)

    def test_a_venv_launcher_would_win(self):
        root = self.layout("macos")
        script = root / "hermes-agent" / "venv" / "bin" / "hermes"
        script.parent.mkdir(parents=True)
        script.write_text("")
        code, out = self.check("macos", root)
        self.assertEqual(code, 1, out)

    def test_sidecar_missing_or_empty(self):
        root = self.layout("macos")
        code, out = self.check("macos", root, "--sidecar", str(self.tmp / "nope"))
        self.assertEqual(code, 1, out)
        empty = self.tmp / "empty"
        empty.write_bytes(b"")
        code, out = self.check("macos", root, "--sidecar", str(empty))
        self.assertEqual(code, 1, out)

    def test_subrosa_code_in_the_package_fails(self):
        root = self.layout("windows")
        (root / "bin" / "subrosa-code.exe").write_bytes(b"MZ")
        code, out = self.check("windows", root, "--scan", str(root))
        self.assertEqual(code, 1, out)
        self.assertIn("subrosa-code", out)

    def test_placeholder_runtime_fails(self):
        root = self.layout("macos")
        (root / "PLACEHOLDER.md").write_text("x")
        code, out = self.check("macos", root)
        self.assertEqual(code, 1, out)


@unittest.skipUnless(sys.platform == "darwin", "codesign and security are macOS tools")
class MacApp(unittest.TestCase):
    """A bundle that wraps an ad hoc signed copy of a system binary."""

    def build(self, entitlements):
        tmp = Path(tempfile.mkdtemp(prefix="check-app-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        app = tmp / "Sub Rosa.app"
        macos = app / "Contents" / "MacOS"
        macos.mkdir(parents=True)
        for name in ("os-june", "june-api"):
            shutil.copy("/usr/bin/true", macos / name)
        shutil.copy(HERE.parent / "src-tauri" / "embedded.provisionprofile", app / "Contents" / "embedded.provisionprofile")
        plist = tmp / "e.plist"
        plist.write_text(entitlements)
        for name in ("os-june", "june-api"):
            subprocess.run(["codesign", "--force", "-s", "-", "--entitlements", str(plist), str(macos / name)], check=True, capture_output=True)
        return app, tmp

    def test_entitlements(self):
        head = '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
        granted = head + "<key>com.apple.developer.associated-domains</key><array><string>webcredentials:x.example</string></array></dict></plist>"
        absent = head + "<key>com.apple.developer.icloud-services</key><array/></dict></plist>"
        app, tmp = self.build(granted)
        # the sidecar carries the app's restricted key: must fail
        code, out = run("--platform", "macos", "--app", str(app))
        self.assertEqual(code, 1, out)
        self.assertIn("june-api claims", out)
        # an app claiming what its profile does not grant: must fail
        app2, _ = self.build(absent)
        code, out = run("--platform", "macos", "--app", str(app2))
        self.assertEqual(code, 1, out)
        self.assertIn("does not grant", out)


if __name__ == "__main__":
    unittest.main()
