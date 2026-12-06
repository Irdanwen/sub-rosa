#!/usr/bin/env python3
"""Refuse a release package that is not the product (run by release.yml).

The 1.98.0 dry run found what no step of the workflow said aloud: the Python
inside the runtime drifted between two builds, and nothing proved that the
runtime sits where the app looks for it. Each check below fails the job with
one clear line, so the build stops before it is signed (the prepared runtime)
or before it is published (the built bundle).

Where the app looks: `src-tauri/src/hermes_bridge/runtime_layout.rs`
(`launcher`, `of_command`) for the runtime, and
`src-tauri/src/hermes_bridge/interpreter.rs` (`find`, since 1.97.4) for its
Python, which a release never replaces by the PATH's. The paths here mirror
them by hand;
`scripts/test_check_release_package.py` lays a runtime out at those paths and
runs this script on it (CI: `desktop.yml`), so a path that moves in one place
only fails a job.

The runtime's Python is EXECUTED when the package is for this machine's
platform and architecture: a Python that does not start, does not answer in
60 s or reports another version than the pin fails the check. Only a package
for another platform or architecture cannot be run here: it is then read, its
header must be a Mach-O or PE binary of the right architecture, and its
version comes from `patchlevel.h`. The check says so when it takes that way.

Usage:
  check-release-package.py --platform macos|windows
      [--runtime DIR]      a `native/hermes` root (the prepared runtime is
                           `.tauri-hermes/hermes`)
      [--sidecar FILE ...] the june-api binary, present and not empty
      [--app APP]          a built macOS bundle: implies its runtime, its
                           `MacOS/june-api`, its entitlements and its profile
      [--scan DIR ...]     trees that must hold no `subrosa-code` file, link
                           or folder
      [--installer FILE]   a built NSIS installer (Windows): its payload is
                           listed with 7-Zip and must hold the runtime, its
                           Python, `hermes.exe` and `june-api.exe`, and no
                           `subrosa-code`
      [--sevenzip EXE]     7-Zip (default: 7z on the PATH, then Program Files)
      [--arch ARCH]        x86_64 or aarch64: the architecture the package is
                           built for (default: read from the Python's header)
      [--allow-unsigned]   skip the entitlement read of an unsigned build
      [--pins FILE]        default scripts/hermes-runtime-pins.env

Exit 0 when every check passes, 1 with one `::error::` line per failure.
"""

from __future__ import annotations

import argparse
import os
import platform as host_platform
import plistlib
import re
import shutil
import struct
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
# Seconds the runtime's Python has to answer. The test shortens it, nothing else.
PYTHON_TIMEOUT = float(os.environ.get("CHECK_RELEASE_PYTHON_TIMEOUT", "60"))
errors: list[str] = []
notes: list[str] = []


def fail(message: str) -> None:
    errors.append(message)


PIN_LINE = re.compile(r"([A-Z][A-Z0-9_]*)=([0-9]+(?:\.[0-9]+)*)")


def read_pins(path: Path) -> dict[str, str]:
    """The pins file's grammar, the same in its three readers: a line is blank,
    a `#` comment, or exactly `KEY=1.2.3` (upper-case key, dotted digits, no
    space, no quote). The macOS script and the Windows script apply the same
    pattern."""
    pins: dict[str, str] = {}
    try:
        text = path.read_text()
    except OSError as exc:
        fail(f"cannot read the runtime pins {path}: {exc}")
        return pins
    for number, line in enumerate(text.splitlines(), 1):
        if not line or line.startswith("#"):
            continue
        match = PIN_LINE.fullmatch(line)
        if not match:
            fail(f"{path}:{number} is not `KEY=1.2.3` (no space, no quote): {line!r}")
            continue
        pins[match.group(1)] = match.group(2)
    return pins


def host_matches(platform: str) -> bool:
    if platform == "windows":
        return sys.platform == "win32"
    return sys.platform == "darwin"


MACHO_CPU = {0x0100000C: "aarch64", 0x01000007: "x86_64"}
PE_MACHINE = {0xAA64: "aarch64", 0x8664: "x86_64"}
MACHO_MAGIC = {0xFEEDFACF: "<", 0xFEEDFACE: "<", 0xCFFAEDFE: ">", 0xCEFAEDFE: ">"}


def host_arch() -> str:
    machine = host_platform.machine().lower()
    return {"arm64": "aarch64", "aarch64": "aarch64", "amd64": "x86_64", "x86_64": "x86_64"}.get(machine, machine)


def binary_header(path: Path) -> tuple[str, set[str]] | None:
    """('macho' | 'pe', the architectures it holds) read from the file header,
    or None when the file is neither."""
    try:
        with path.open("rb") as handle:
            head = handle.read(4096)
    except OSError:
        return None
    if len(head) >= 8 and head[:2] == b"MZ":
        offset = struct.unpack_from("<I", head, 0x3C)[0] if len(head) >= 0x40 else 0
        try:
            with path.open("rb") as handle:
                handle.seek(offset)
                pe = handle.read(6)
        except OSError:
            return None
        if pe[:4] == b"PE\0\0" and len(pe) == 6:
            machine = struct.unpack("<H", pe[4:6])[0]
            return "pe", {PE_MACHINE.get(machine, f"machine-{machine:#x}")}
        return None
    if len(head) < 8:
        return None
    big = struct.unpack(">I", head[:4])[0]
    if big in (0xCAFEBABE, 0xCAFEBABF):  # a universal binary: its slices
        count = struct.unpack(">I", head[4:8])[0]
        size = 20 if big == 0xCAFEBABE else 32
        archs = set()
        for index in range(min(count, 8)):
            entry = 8 + index * size
            if entry + 4 > len(head):
                break
            cpu = struct.unpack(">I", head[entry : entry + 4])[0]
            archs.add(MACHO_CPU.get(cpu, f"cpu-{cpu:#x}"))
        return ("macho", archs) if archs else None
    little = struct.unpack("<I", head[:4])[0]
    if little in (0xFEEDFACF, 0xFEEDFACE):
        cpu = struct.unpack("<I", head[4:8])[0]
        return "macho", {MACHO_CPU.get(cpu, f"cpu-{cpu:#x}")}
    return None


def header_version(runtime: Path) -> str | None:
    for header in (runtime / "python" / "current").rglob("patchlevel.h"):
        match = re.search(r'#define\s+PY_VERSION\s+"([0-9.]+)', header.read_text(errors="replace"))
        if match:
            return match.group(1)
    return None


def check_python_version(python: Path, runtime: Path, platform: str, pinned: str, arch: str | None) -> None:
    """Run the Python and compare its version with the pin, whenever it can run
    here. A package for another platform or architecture cannot: its header is
    checked instead, and the version is read from its `patchlevel.h`."""
    header = binary_header(python)
    wanted_kind = "pe" if platform == "windows" else "macho"
    here = host_matches(platform)
    package_archs = header[1] if header and header[0] == wanted_kind else None
    if arch and package_archs is not None and arch not in package_archs:
        fail(f"{python} is built for {', '.join(sorted(package_archs))}, not {arch}")
        return
    runs_here = here and (package_archs is None or host_arch() in package_archs)
    if header is not None and header[0] != wanted_kind:
        fail(f"{python} is a {header[0]} binary: a {platform} package needs a {wanted_kind} one")
        return
    if runs_here:
        try:
            out = subprocess.run(
                [str(python), "-c", "import platform; print(platform.python_version())"],
                capture_output=True,
                text=True,
                timeout=PYTHON_TIMEOUT,
            )
        except subprocess.TimeoutExpired:
            fail(f"the runtime's Python {python} did not answer within {PYTHON_TIMEOUT:g} s")
            return
        except OSError as exc:
            fail(f"the runtime's Python {python} cannot be executed: {exc}")
            return
        if out.returncode != 0:
            detail = (out.stderr or out.stdout).strip().splitlines()[-1:] or [""]
            fail(f"the runtime's Python {python} exited {out.returncode}: {detail[0]}")
            return
        actual = out.stdout.strip()
        if actual != pinned:
            fail(f"the runtime's Python is {actual}, scripts/hermes-runtime-pins.env pins {pinned}")
        return
    # Cannot run here: say why, then read the file instead.
    if package_archs is None:
        fail(f"{python} is not a {wanted_kind} {platform} binary (its header says otherwise): cannot be verified")
        return
    notes.append(
        f"{python} is a {platform} binary for {', '.join(sorted(package_archs))}; this host is "
        f"{sys.platform}/{host_arch()}, so it is verified by its header and patchlevel.h, not executed"
    )
    actual = header_version(runtime)
    if actual is None:
        fail(f"no patchlevel.h beside {python}: the version of a Python that cannot run here is unknown")
    elif actual != pinned:
        fail(f"the runtime's Python is {actual}, scripts/hermes-runtime-pins.env pins {pinned}")


def check_runtime(runtime: Path, platform: str, pins: dict[str, str], arch: str | None = None) -> None:
    windows = platform == "windows"
    # runtime_layout::bundled: the launcher, then `launcher()` for the interpreter.
    command = runtime / "bin" / ("hermes.exe" if windows else "hermes")
    python = runtime / "python" / "current" / ("python.exe" if windows else "bin/python3.11")
    source = runtime / "hermes-agent"

    if (runtime / "PLACEHOLDER.md").exists():
        fail(f"the bundled Hermes runtime at {runtime} is the placeholder, not the runtime")
        return
    if not command.is_file():
        fail(f"the Hermes launcher is missing: {command} (runtime_layout::bundled looks for it there)")
    if not source.is_dir():
        fail(f"the Hermes source is missing: {source} (runtime_layout::of_command requires it beside the launcher)")
    elif not (source / "pyproject.toml").is_file():
        fail(f"the Hermes source has no pyproject.toml: {source}")
    if not python.is_file():
        fail(
            f"the runtime's Python is not where interpreter::find expects it: {python}"
        )
        return
    if not windows and sys.platform != "win32" and not (python.stat().st_mode & 0o111):
        fail(f"the runtime's Python is not executable: {python}")
    if not windows and sys.platform != "win32" and command.is_file() and not (command.stat().st_mode & 0o111):
        fail(f"the Hermes launcher is not executable: {command}")

    # `launcher` is only chosen when no venv script exists, and
    # interpreter::find then reads the launcher's interpreter. A venv script would win and move the
    # interpreter: it must not exist.
    venv_script = source / "venv" / ("Scripts/hermes.exe" if windows else "bin/hermes")
    if venv_script.exists():
        fail(f"a venv launcher exists at {venv_script}: the app would take it and look for another Python")

    pinned = pins.get("HERMES_PYTHON_VERSION")
    if not pinned:
        fail("scripts/hermes-runtime-pins.env pins no HERMES_PYTHON_VERSION")
        return
    check_python_version(python, runtime, platform, pinned, arch)


def check_sidecar(path: Path) -> None:
    if not path.is_file():
        fail(f"the june-api sidecar is missing: {path}")
    elif path.stat().st_size == 0:
        fail(f"the june-api sidecar is empty: {path}")


def check_no_code_binary(root: Path) -> None:
    """No file, link (dangling or not) or folder named `subrosa-code*`, in the
    tree or in the NSIS listing. Links are not followed."""
    if not root.exists() and not root.is_symlink():
        fail(f"cannot scan {root} for subrosa-code: it does not exist")
        return
    found = []
    for here, dirs, files in os.walk(root, followlinks=False):
        found += [Path(here) / name for name in dirs + files if name.lower().startswith("subrosa-code")]
    for path in found[:5]:
        fail(f"`subrosa-code` is in the package ({path}); it ships only as a developer CLI behind the code-cli feature")


NSIS_REQUIRED = (
    "native/hermes/bin/hermes.exe",
    "native/hermes/python/current/python.exe",
    "native/hermes/hermes-agent/pyproject.toml",
)


def find_sevenzip(given: Path | None) -> str | None:
    if given:
        return str(given)
    for name in ("7z", "7zz", "7za"):
        found = shutil.which(name)
        if found:
            return found
    for base in (os.environ.get("ProgramFiles"), os.environ.get("ProgramFiles(x86)")):
        candidate = Path(base) / "7-Zip" / "7z.exe" if base else None
        if candidate and candidate.is_file():
            return str(candidate)
    return None


def installer_paths(listing: str) -> list[str]:
    """The `Path = ` lines of `7z l -slt`, with `/` separators. The first one
    names the archive itself."""
    paths = [line[7:].strip().replace("\\", "/") for line in listing.splitlines() if line.startswith("Path = ")]
    return paths[1:]


def check_installer(installer: Path, sevenzip: Path | None) -> None:
    """Read INSIDE the built NSIS installer: what it embeds is what ships."""
    if not installer.is_file():
        fail(f"no installer at {installer}")
        return
    exe = find_sevenzip(sevenzip)
    if exe is None:
        fail("7-Zip not found: cannot list the installer's payload")
        return
    try:
        done = subprocess.run([exe, "l", "-slt", str(installer)], capture_output=True, text=True, timeout=300)
    except (OSError, subprocess.TimeoutExpired) as exc:
        fail(f"7-Zip could not list {installer}: {exc}")
        return
    paths = installer_paths(done.stdout)
    if done.returncode != 0 or not paths:
        fail(f"7-Zip could not list {installer} (exit {done.returncode}): {(done.stderr or done.stdout).strip()[-200:]}")
        return
    lowered = [p.lower() for p in paths]
    for expected in NSIS_REQUIRED:
        if not any(p.endswith(expected.lower()) for p in lowered):
            fail(f"the installer does not contain {expected}")
    if not any(p.rsplit("/", 1)[-1] == "june-api.exe" for p in lowered):
        fail("the installer does not contain the june-api sidecar (june-api.exe)")
    for path, low in zip(paths, lowered):
        if any(part.startswith("subrosa-code") for part in low.split("/")):
            fail(f"`subrosa-code` is inside the installer ({path})")
            break


def restricted_keys(entitlements: dict) -> list[str]:
    return sorted(
        key for key in entitlements if key.startswith("com.apple.developer.") or key == "com.apple.application-identifier"
    )


def signed_entitlements(binary: Path) -> dict | None:
    done = subprocess.run(
        ["codesign", "-d", "--entitlements", ":-", str(binary)],
        capture_output=True,
        timeout=60,
    )
    data = done.stdout.strip()
    if not data:
        return None if b"not signed" in done.stderr else {}
    try:
        return plistlib.loads(data)
    except Exception:
        return {}


def profile_entitlements(profile: Path) -> dict:
    """The entitlements a provisioning profile grants. `security cms -D` cannot
    decode it when HOME is not a real login's (a fake HOME, some runners):
    `openssl smime` reads the same CMS envelope without the keychain, so it
    takes over, and the check fails only when both cannot."""
    decoders = (
        ["security", "cms", "-D", "-i", str(profile)],
        ["openssl", "smime", "-verify", "-noverify", "-inform", "der", "-in", str(profile)],
    )
    for command in decoders:
        try:
            done = subprocess.run(command, capture_output=True, timeout=60)
            if done.returncode != 0:
                continue
            return plistlib.loads(done.stdout).get("Entitlements", {})
        except (OSError, subprocess.SubprocessError, ValueError, plistlib.InvalidFileException):
            continue
    fail(f"cannot decode the provisioning profile {profile}")
    return {}


def is_macho(path: Path) -> bool:
    try:
        with path.open("rb") as handle:
            magic = handle.read(4)
    except OSError:
        return False
    return magic in {
        bytes.fromhex(value)
        for value in ("feedface", "cefaedfe", "feedfacf", "cffaedfe", "cafebabe", "bebafeca", "cafebabf", "bfbafeca")
    }


def check_entitlements(app: Path, allow_unsigned: bool) -> None:
    """AMFI kills an app that claims a restricted entitlement its embedded
    profile does not grant (1.74.0). Only the app itself may carry one."""
    contents = app / "Contents"
    main = contents / "MacOS" / "os-june"
    candidates = [p for p in (contents / "MacOS").glob("*") if p.is_file() and is_macho(p)]
    for helper in (contents / "Resources" / "native" / "bin").glob("*.app"):
        candidates += [p for p in (helper / "Contents" / "MacOS").glob("*") if p.is_file() and is_macho(p)]
    if main not in candidates:
        fail(f"the app executable is missing: {main}")
        return
    profile = contents / "embedded.provisionprofile"
    granted = profile_entitlements(profile) if profile.is_file() else None
    for binary in candidates:
        claimed = signed_entitlements(binary)
        if claimed is None and allow_unsigned:
            continue
        if claimed is None:
            fail(f"{binary.name} is not signed: entitlements cannot be read")
            continue
        keys = [k for k in restricted_keys(claimed) if k != "com.apple.developer.team-identifier"]
        if binary == main:
            if keys and granted is None:
                fail(f"the app claims {', '.join(keys)} but Contents/embedded.provisionprofile is absent: macOS would kill it at launch")
            for key in keys:
                if granted is None:
                    continue
                if key not in granted:
                    fail(f"the app claims {key}, which its embedded provisioning profile does not grant: macOS would kill it at launch")
                elif key == "com.apple.application-identifier" and claimed[key] != granted[key]:
                    fail(f"the app's {key} is {claimed[key]!r}, its profile grants {granted[key]!r}: macOS would kill it at launch")
        elif keys:
            fail(f"{binary.name} claims {', '.join(keys)}: only the app, which carries the profile, may")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--platform", choices=["macos", "windows"], required=True)
    parser.add_argument("--runtime", type=Path)
    parser.add_argument("--sidecar", type=Path, action="append", default=[])
    parser.add_argument("--app", type=Path)
    parser.add_argument("--scan", type=Path, action="append", default=[])
    parser.add_argument("--allow-unsigned", action="store_true", help="a build with no signing identity: skip the entitlement read")
    parser.add_argument("--installer", type=Path, action="append", default=[])
    parser.add_argument("--sevenzip", type=Path)
    parser.add_argument("--arch", choices=["x86_64", "aarch64"])
    parser.add_argument("--pins", type=Path, default=HERE / "hermes-runtime-pins.env")
    args = parser.parse_args()

    pins = read_pins(args.pins)
    runtimes: list[Path] = [args.runtime] if args.runtime else []
    sidecars = list(args.sidecar)
    scans = list(args.scan)
    if args.app:
        if args.platform != "macos":
            parser.error("--app is a macOS bundle")
        if not args.app.is_dir():
            fail(f"no app bundle at {args.app}")
        else:
            runtimes.append(args.app / "Contents" / "Resources" / "native" / "hermes")
            sidecars.append(args.app / "Contents" / "MacOS" / "june-api")
            scans.append(args.app)
            check_entitlements(args.app, args.allow_unsigned)
    if args.installer and args.platform != "windows":
        parser.error("--installer is an NSIS installer: Windows")
    if not runtimes and not args.app and not args.installer:
        parser.error("nothing to check: give --runtime, --app or --installer")
    for installer in args.installer:
        check_installer(installer, args.sevenzip)
    for runtime in runtimes:
        check_runtime(runtime, args.platform, pins, args.arch)
    for sidecar in sidecars:
        check_sidecar(sidecar)
    for root in scans:
        check_no_code_binary(root)

    for note in notes:
        print(f"::warning::{note}")
    for message in errors:
        print(f"::error::{message}")
    if errors:
        print(f"release package check FAILED ({len(errors)} problem(s))", file=sys.stderr)
        return 1
    print("release package check passed")
    return 0


if __name__ == "__main__":
    sys.exit(main())
