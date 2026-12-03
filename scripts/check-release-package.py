#!/usr/bin/env python3
"""Refuse a release package that is not the product (run by release.yml).

The 1.98.0 dry run found what no step of the workflow said aloud: the Python
inside the runtime drifted between two builds, and nothing proved that the
runtime sits where the app looks for it. Each check below fails the job with
one clear line, so the build stops before it is signed (the prepared runtime)
or before it is published (the built bundle).

Where the app looks: `src-tauri/src/hermes_bridge/runtime_layout.rs`
(`launcher`, `of_command`, `python_of`). The paths here mirror it, and the
test `src/test/release-package-check.test.ts` runs this script on a staged
tree to keep both in step.

Usage:
  check-release-package.py --platform macos|windows
      [--runtime DIR]      a `native/hermes` root (the prepared runtime is
                           `.tauri-hermes/hermes`)
      [--sidecar FILE ...] the june-api binary, present and not empty
      [--app APP]          a built macOS bundle: implies its runtime, its
                           `MacOS/june-api`, its entitlements and its profile
      [--scan DIR ...]     trees that must hold no `subrosa-code` binary
      [--allow-unsigned]   skip the entitlement read of an unsigned build
      [--pins FILE]        default scripts/hermes-runtime-pins.env

Exit 0 when every check passes, 1 with one `::error::` line per failure.
"""

from __future__ import annotations

import argparse
import plistlib
import re
import subprocess
import sys
from pathlib import Path

HERE = Path(__file__).resolve().parent
errors: list[str] = []
notes: list[str] = []


def fail(message: str) -> None:
    errors.append(message)


def read_pins(path: Path) -> dict[str, str]:
    pins: dict[str, str] = {}
    try:
        text = path.read_text()
    except OSError as exc:
        fail(f"cannot read the runtime pins {path}: {exc}")
        return pins
    for line in text.splitlines():
        match = re.fullmatch(r"([A-Z_]+)=(\S+)", line)
        if match:
            pins[match.group(1)] = match.group(2)
    return pins


def host_matches(platform: str) -> bool:
    if platform == "windows":
        return sys.platform == "win32"
    return sys.platform == "darwin"


def python_version_of(python: Path, runtime: Path, platform: str) -> str | None:
    """The interpreter's version: asked of it when it can run here, else read
    from the headers that ship beside it (`patchlevel.h`)."""
    if host_matches(platform):
        try:
            out = subprocess.run(
                [str(python), "-c", "import platform; print(platform.python_version())"],
                capture_output=True,
                text=True,
                timeout=60,
                check=True,
            )
            return out.stdout.strip()
        except (OSError, subprocess.SubprocessError):
            return None
    for header in (runtime / "python" / "current").rglob("patchlevel.h"):
        match = re.search(r'#define\s+PY_VERSION\s+"([0-9.]+)', header.read_text(errors="replace"))
        if match:
            return match.group(1)
    return None


def check_runtime(runtime: Path, platform: str, pins: dict[str, str]) -> None:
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
            f"the runtime's Python is not where runtime_layout::python_of expects it: {python}"
        )
        return
    if not windows and sys.platform != "win32" and not (python.stat().st_mode & 0o111):
        fail(f"the runtime's Python is not executable: {python}")
    if not windows and sys.platform != "win32" and command.is_file() and not (command.stat().st_mode & 0o111):
        fail(f"the Hermes launcher is not executable: {command}")

    # `launcher` is only chosen when no venv script exists, and python_of then
    # reads the launcher's interpreter. A venv script would win and move the
    # interpreter: it must not exist.
    venv_script = source / "venv" / ("Scripts/hermes.exe" if windows else "bin/hermes")
    if venv_script.exists():
        fail(f"a venv launcher exists at {venv_script}: the app would take it and look for another Python")

    pinned = pins.get("HERMES_PYTHON_VERSION")
    if not pinned:
        fail("scripts/hermes-runtime-pins.env pins no HERMES_PYTHON_VERSION")
        return
    actual = python_version_of(python, runtime, platform)
    if actual is None:
        notes.append(f"could not read the Python version of {python} on this host; the pin {pinned} is unchecked")
    elif actual != pinned:
        fail(f"the runtime's Python is {actual}, scripts/hermes-runtime-pins.env pins {pinned}")


def check_sidecar(path: Path) -> None:
    if not path.is_file():
        fail(f"the june-api sidecar is missing: {path}")
    elif path.stat().st_size == 0:
        fail(f"the june-api sidecar is empty: {path}")


def check_no_code_binary(root: Path) -> None:
    if not root.exists():
        fail(f"cannot scan {root} for subrosa-code: it does not exist")
        return
    found = [p for p in root.rglob("*") if p.name.lower().startswith("subrosa-code") and p.is_file()]
    for path in found[:5]:
        fail(f"the `subrosa-code` binary is in the package ({path}); it ships only as a developer CLI behind the code-cli feature")


def restricted_keys(entitlements: dict) -> list[str]:
    return sorted(key for key in entitlements if key.startswith("com.apple.developer."))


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
    done = subprocess.run(
        ["security", "cms", "-D", "-i", str(profile)], capture_output=True, timeout=60
    )
    if done.returncode != 0:
        fail(f"cannot decode the provisioning profile {profile}")
        return {}
    return plistlib.loads(done.stdout).get("Entitlements", {})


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
                if granted is not None and key not in granted:
                    fail(f"the app claims {key}, which its embedded provisioning profile does not grant: macOS would kill it at launch")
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
    if not runtimes and not args.app:
        parser.error("nothing to check: give --runtime or --app")
    for runtime in runtimes:
        check_runtime(runtime, args.platform, pins)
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
