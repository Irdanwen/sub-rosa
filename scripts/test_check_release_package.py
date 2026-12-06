"""Run: python3 -I scripts/test_check_release_package.py

Lays out a runtime the way scripts/bundle-hermes-runtime*.{sh,ps1} do, then
runs scripts/check-release-package.py on it: once in the way that must pass,
then once per defect that must fail.
"""

import os
import platform as host_platform
import shutil
import struct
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


def run(*args, env=None):
    done = subprocess.run(
        [sys.executable, "-I", str(CHECK), *args],
        capture_output=True,
        text=True,
        env={**os.environ, **(env or {})},
    )
    return done.returncode, done.stdout + done.stderr


HOST_ARCH = {"arm64": "aarch64", "aarch64": "aarch64", "amd64": "x86_64", "x86_64": "x86_64"}[host_platform.machine().lower()]
OTHER_ARCH = "x86_64" if HOST_ARCH == "aarch64" else "aarch64"


def macho(arch):
    """A Mach-O 64 header, as far as a header check reads it."""
    cpu = {"aarch64": 0x0100000C, "x86_64": 0x01000007}[arch]
    return struct.pack("<II", 0xFEEDFACF, cpu) + b"\0" * 64


def pe(arch):
    """A PE header: MZ, the offset of `PE\\0\\0` at 0x3c, the machine."""
    machine = {"aarch64": 0xAA64, "x86_64": 0x8664}[arch]
    head = bytearray(0x80)
    head[:2] = b"MZ"
    struct.pack_into("<I", head, 0x3C, 0x40)
    head[0x40:0x44] = b"PE\0\0"
    struct.pack_into("<H", head, 0x44, machine)
    return bytes(head)


def runs_here(platform):
    return (platform == "macos" and sys.platform == "darwin") or (platform == "windows" and sys.platform == "win32")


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

    def layout(self, platform, version=None, arch=None, python_bytes=None):
        """A runtime laid out as the bundle scripts do. Its interpreter is a
        stub that answers with `version` where this host can run one for the
        platform (the host's own on Windows), else a file with the header of a
        binary for `arch` (default: the host's) and the version in its
        `patchlevel.h`."""
        version = version or self.pinned()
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
        if python_bytes is not None:
            python.write_bytes(python_bytes)
        elif runs_here(platform) and arch in (None, HOST_ARCH):
            if sys.platform == "win32":
                shutil.copy(sys.executable, python)
            else:
                python.write_text(f"#!/bin/sh\necho {version}\n")
        else:
            python.write_bytes((pe if windows else macho)(arch or HOST_ARCH))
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

    def test_python_missing_where_the_interpreter_looks(self):
        for platform, rel in (("macos", "bin/python3.11"), ("windows", "python.exe")):
            root = self.layout(platform)
            (root / "python" / "current" / rel).unlink()
            code, out = self.check(platform, root)
            self.assertEqual(code, 1, out)
            self.assertIn("interpreter::find", out)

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

    def host_platform_name(self):
        return "windows" if sys.platform == "win32" else "macos"

    @unittest.skipIf(sys.platform not in ("darwin", "win32"), "a runtime for this host's platform")
    def test_a_python_that_does_not_run_fails(self):
        platform = self.host_platform_name()
        if sys.platform == "win32":
            root = self.layout(platform, python_bytes=pe(HOST_ARCH))  # a header, not a program
        else:
            root = self.layout(platform)
            (root / "python" / "current" / "bin" / "python3.11").write_text("#!/bin/sh\nexit 1\n")
        code, out = self.check(platform, root)
        self.assertEqual(code, 1, out)
        self.assertIn("Python", out)

    @unittest.skipUnless(sys.platform == "darwin", "a shell stub stands in for the interpreter")
    def test_a_python_that_crashes_names_its_exit_and_its_message(self):
        root = self.layout("macos")
        (root / "python" / "current" / "bin" / "python3.11").write_text("#!/bin/sh\necho dyld: library not loaded >&2\nexit 7\n")
        code, out = self.check("macos", root)
        self.assertEqual(code, 1, out)
        self.assertIn("exited 7", out)
        self.assertIn("library not loaded", out)

    @unittest.skipUnless(sys.platform == "darwin", "a shell stub stands in for the interpreter")
    def test_a_python_that_does_not_answer_in_time_fails(self):
        root = self.layout("macos")
        (root / "python" / "current" / "bin" / "python3.11").write_text("#!/bin/sh\nsleep 20\n")
        code, out = run(
            "--platform", "macos", "--runtime", str(root), "--pins", str(self.pins),
            env={"CHECK_RELEASE_PYTHON_TIMEOUT": "1"},
        )
        self.assertEqual(code, 1, out)
        self.assertIn("did not answer", out)

    def test_another_architecture_is_read_not_run(self):
        """The one case a Python is not executed: say so, check its header, read its version."""
        for platform in ("macos", "windows"):
            root = self.layout(platform, arch=OTHER_ARCH)
            code, out = self.check(platform, root)
            self.assertEqual(code, 0, out)
            self.assertIn("not executed", out)
            self.assertIn(OTHER_ARCH, out)

    def test_another_architecture_still_pays_for_its_version(self):
        for platform in ("macos", "windows"):
            code, out = self.check(platform, self.layout(platform, "3.11.16", arch=OTHER_ARCH))
            self.assertEqual(code, 1, out)
            self.assertIn(f"pins {self.pinned()}", out)

    def test_another_architecture_must_be_the_one_asked_for(self):
        root = self.layout("macos", arch=OTHER_ARCH)
        code, out = self.check("macos", root, "--arch", HOST_ARCH)
        self.assertEqual(code, 1, out)
        self.assertIn(f"not {HOST_ARCH}", out)

    def test_a_file_that_is_no_binary_is_not_read_as_one(self):
        """On a host that cannot run it, a stub or a text file proves nothing."""
        platform = "windows" if sys.platform != "win32" else "macos"
        root = self.layout(platform, python_bytes=b"#!/bin/sh\necho 3.11.18\n")
        code, out = self.check(platform, root)
        self.assertEqual(code, 1, out)
        self.assertIn("cannot be verified", out)

    def test_a_windows_python_in_a_macos_package_fails(self):
        root = self.layout("macos", python_bytes=pe(HOST_ARCH))
        code, out = self.check("macos", root)
        self.assertEqual(code, 1, out)
        self.assertIn("needs a macho", out)

    def test_another_architecture_without_headers_fails(self):
        root = self.layout("windows", arch=OTHER_ARCH)
        shutil.rmtree(root / "python" / "current" / "include")
        code, out = self.check("windows", root)
        self.assertEqual(code, 1, out)
        self.assertIn("patchlevel.h", out)

    def test_the_pins_grammar_is_strict(self):
        for text in ("HERMES_PYTHON_VERSION=3.11.18 \n", "HERMES_PYTHON_VERSION = 3.11.18\n", 'HERMES_PYTHON_VERSION="3.11.18"\n', "hermes=3.11.18\n"):
            self.pins.write_text(text)
            code, out = self.check("macos", self.layout("macos"))
            self.assertEqual(code, 1, (text, out))
            self.assertIn("is not `KEY=1.2.3`", out)
            shutil.rmtree(self.tmp / "hermes-macos")
        self.pins.write_text(f"# a comment\n\nHERMES_PYTHON_VERSION={self.pinned()}\r\nHERMES_UV_VERSION=0.13.12\r\n")
        code, out = self.check("macos", self.layout("macos"))
        self.assertEqual(code, 0, out)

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

    def test_subrosa_code_as_a_link_or_a_folder_fails(self):
        root = self.layout("macos")
        link = root / "bin" / "subrosa-code"
        try:
            link.symlink_to(self.tmp / "nowhere")  # dangling
        except OSError:
            self.skipTest("symbolic links need a privilege here")
        code, out = self.check("macos", root, "--scan", str(root))
        self.assertEqual(code, 1, out)
        self.assertIn("subrosa-code", out)
        link.unlink()
        (root / "bin" / "subrosa-code").mkdir()
        (root / "bin" / "subrosa-code" / "anything").write_bytes(b"x")
        code, out = self.check("macos", root, "--scan", str(root))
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

    def build(self, entitlements, sidecar=None):
        tmp = Path(tempfile.mkdtemp(prefix="check-app-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        app = tmp / "Sub Rosa.app"
        macos = app / "Contents" / "MacOS"
        macos.mkdir(parents=True)
        for name in ("os-june", "june-api"):
            shutil.copy("/usr/bin/true", macos / name)
        shutil.copy(HERE.parent / "src-tauri" / "embedded.provisionprofile", app / "Contents" / "embedded.provisionprofile")
        for name, text in (("os-june", entitlements), ("june-api", sidecar or entitlements)):
            plist = tmp / f"{name}.plist"
            plist.write_text(text)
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

    def test_the_profile_is_read_when_security_cannot_decode_it(self):
        """`security cms -D` fails under a fake HOME: openssl takes over, and
        the check fails only when both decoders do."""
        head = '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
        absent = head + "<key>com.apple.developer.icloud-services</key><array/></dict></plist>"
        app, tmp = self.build(absent)
        shim = tmp / "shim"
        shim.mkdir()
        (shim / "security").write_text("#!/bin/sh\nexit 1\n")
        (shim / "security").chmod(0o755)
        path = f"{shim}{os.pathsep}{os.environ['PATH']}"
        code, out = run("--platform", "macos", "--app", str(app), env={"PATH": path})
        self.assertNotIn("cannot decode", out)
        self.assertIn("does not grant", out)  # the profile was read all the same
        # neither decoder works: the one failing line
        (shim / "openssl").write_text("#!/bin/sh\nexit 1\n")
        (shim / "openssl").chmod(0o755)
        code, out = run("--platform", "macos", "--app", str(app), env={"PATH": path})
        self.assertEqual(code, 1, out)
        self.assertIn("cannot decode the provisioning profile", out)

    def test_the_application_identifier_is_the_profiles(self):
        head = '<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict>'
        none = head + "</dict></plist>"
        profile = subprocess.run(
            ["security", "cms", "-D", "-i", str(HERE.parent / "src-tauri" / "embedded.provisionprofile")], capture_output=True, check=True
        ).stdout
        import plistlib

        granted_id = plistlib.loads(profile)["Entitlements"]["com.apple.application-identifier"]

        def claiming(identifier):
            return head + f"<key>com.apple.application-identifier</key><string>{identifier}</string></dict></plist>"

        app, _ = self.build(claiming(granted_id), none)
        code, out = run("--platform", "macos", "--app", str(app))
        self.assertNotIn("application-identifier", out)  # (the bundle holds no runtime: other errors)
        app, _ = self.build(claiming("OTHERTEAM.xyz.other.app"), none)
        code, out = run("--platform", "macos", "--app", str(app))
        self.assertEqual(code, 1, out)
        self.assertIn("com.apple.application-identifier", out)
        self.assertIn("grants", out)
        # on the sidecar it is forbidden, even with the right value
        app, _ = self.build(claiming(granted_id), claiming(granted_id))
        code, out = run("--platform", "macos", "--app", str(app))
        self.assertEqual(code, 1, out)
        self.assertIn("june-api claims com.apple.application-identifier", out)


def find_sevenzip():
    for name in ("7z", "7zz", "7za"):
        found = shutil.which(name)
        if found:
            return found
    base = os.environ.get("ProgramFiles")
    candidate = Path(base) / "7-Zip" / "7z.exe" if base else None
    return str(candidate) if candidate and candidate.is_file() else None


SEVENZIP = find_sevenzip()
PAYLOAD = (
    "native/hermes/bin/hermes.exe",
    "native/hermes/python/current/python.exe",
    "native/hermes/hermes-agent/pyproject.toml",
    "june-api.exe",
    "os-june.exe",
)


@unittest.skipUnless(SEVENZIP, "7-Zip is not installed (the Windows runners have it)")
class Installer(unittest.TestCase):
    """The installer is read from the inside. A 7z archive of an NSIS-shaped
    payload stands in for the NSIS installer: `7z l` lists both alike."""

    def pack(self, files):
        tmp = Path(tempfile.mkdtemp(prefix="check-installer-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        src = tmp / "payload"
        for name in files:
            path = src / name
            path.parent.mkdir(parents=True, exist_ok=True)
            path.write_bytes(b"x")
        out = tmp / "Sub Rosa_1.0.0_x64-setup.exe"
        subprocess.run([SEVENZIP, "a", "-t7z", str(out), "."], cwd=src, check=True, capture_output=True)
        return out

    def check(self, installer):
        return run("--platform", "windows", "--installer", str(installer), "--sevenzip", SEVENZIP)

    def test_a_complete_installer_passes(self):
        code, out = self.check(self.pack(PAYLOAD))
        self.assertEqual(code, 0, out)

    def test_each_missing_part_fails(self):
        for missing in PAYLOAD[:4]:
            code, out = self.check(self.pack([f for f in PAYLOAD if f != missing]))
            self.assertEqual(code, 1, (missing, out))
            self.assertIn(missing.rsplit("/", 1)[-1], out)

    def test_subrosa_code_inside_fails(self):
        for extra in ("subrosa-code.exe", "bin/Subrosa-Code.exe", "subrosa-code/x.dll"):
            code, out = self.check(self.pack([*PAYLOAD, extra]))
            self.assertEqual(code, 1, (extra, out))
            self.assertIn("subrosa-code", out)

    def test_a_file_that_is_no_archive_fails(self):
        tmp = Path(tempfile.mkdtemp(prefix="check-installer-"))
        self.addCleanup(shutil.rmtree, tmp, True)
        bogus = tmp / "setup.exe"
        bogus.write_bytes(b"not an installer")
        code, out = self.check(bogus)
        self.assertEqual(code, 1, out)

    def test_no_7zip_fails(self):
        code, out = run("--platform", "windows", "--installer", str(self.pack(PAYLOAD)), "--sevenzip", "/nonexistent/7z")
        self.assertEqual(code, 1, out)


if __name__ == "__main__":
    unittest.main()
