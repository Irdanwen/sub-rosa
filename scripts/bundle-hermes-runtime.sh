#!/usr/bin/env bash
# Builds the self-contained Hermes runtime that ships inside the app bundle
# (Resources/native/hermes), so a fresh install needs no multi-minute GitHub
# download on first launch. `hermes_bridge.rs` prefers this bundled runtime
# (`bundled_hermes_command`) and falls back to the on-device managed install
# when it is absent, so dev builds keep working without running this script.
#
# Layout produced under .tauri-hermes/hermes/ (repo root):
#   bin/hermes        relocatable launcher (resolves everything relative to
#                     itself, so it survives /Applications, renames, and
#                     Gatekeeper app translocation)
#   python/current/   standalone CPython (uv-managed python-build-standalone,
#                     relocatable by design)
#   hermes-agent/     the pinned source checkout + its uv-synced venv
#
# Design notes, hard-won:
# - The commit/sha256 pins are read from src-tauri/src/hermes_bridge.rs so the
#   bundled runtime and the managed-install fallback can never drift apart.
# - Dependencies install via `uv sync --extra all --locked` — the same
#   hash-verified tier the on-device installer uses (install.sh "python-deps").
# - The launcher runs the BASE python, not the venv python: venvs encode
#   absolute build-machine paths (pyvenv.cfg home, bin symlinks, shebangs)
#   and cannot be relocated reliably. A .pth in the base interpreter's
#   site-packages adds the checkout and the venv's site-packages via paths
#   RELATIVE to the .pth itself. This also makes bare `sys.executable`
#   invocations work (the gateway's launchd job re-execs the interpreter
#   directly, bypassing our launcher).
# - sitecustomize.py pins sys.dont_write_bytecode and compileall uses
#   checked-hash invalidation: Python must never write .pyc files into the
#   bundle after signing, or it would break the app's code signature seal.
# - Every Mach-O (python binary, dylibs, extension .so's) is signed with the
#   Developer ID + hardened runtime when APPLE_SIGNING_IDENTITY is set;
#   notarization rejects unsigned executables anywhere in the app.
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
out_parent="$root/.tauri-hermes"
out="$out_parent/hermes"
# The exact CPython, pinned once for every platform (scripts/hermes-runtime-pins.env).
# The same grammar as the Windows script and check-release-package.py: a line is
# exactly `KEY=1.2.3` (a CR from a CRLF checkout is dropped, nothing else).
python_version="$(tr -d '\r' <"$root/scripts/hermes-runtime-pins.env" | sed -n 's/^HERMES_PYTHON_VERSION=\([0-9][0-9.]*\)$/\1/p')"
if ! [[ "$python_version" =~ ^3\.11\.[0-9]+$ ]]; then
  printf '[bundle-hermes] no HERMES_PYTHON_VERSION=3.11.N in scripts/hermes-runtime-pins.env\n' >&2; exit 1
fi
bridge_rs="$root/src-tauri/src/hermes_bridge.rs"

log() { printf '\033[1;34m[bundle-hermes]\033[0m %s\n' "$*"; }
die() { printf '\033[1;31m[bundle-hermes]\033[0m %s\n' "$*" >&2; exit 1; }

ensure_no_symlinks() {
  local leftover_links
  leftover_links="$(find "$out" -type l | head -5)"
  [ -z "$leftover_links" ] || die "bundle still contains symlinks:
$leftover_links"
}

sign_macho_files() {
  if [ -n "${APPLE_SIGNING_IDENTITY:-}" ]; then
    log "signing Mach-O files as: $APPLE_SIGNING_IDENTITY"
    local signed=0
    while IFS= read -r -d '' candidate; do
      if file -b "$candidate" | grep -q 'Mach-O'; then
        codesign --force --timestamp --options runtime \
          --sign "$APPLE_SIGNING_IDENTITY" "$candidate"
        signed=$((signed + 1))
      fi
    done < <(find "$out" -type f \( -name '*.so' -o -name '*.dylib' -o -perm -u+x \) -print0)
    log "signed $signed Mach-O files"
  else
    log "APPLE_SIGNING_IDENTITY not set; skipping codesign (dev bundle)"
  fi
}

run_self_test() {
  log "self-test: running the launcher from a relocated copy"
  local selftest_root selftest test_home version_output
  selftest_root="$(mktemp -d)"
  trap 'rm -rf "$selftest_root"' EXIT
  selftest="$selftest_root/re located"
  mkdir -p "$selftest"
  cp -R "$out" "$selftest/hermes"
  test_home="$selftest_root/hermes-home"
  mkdir -p "$test_home"
  version_output="$(HERMES_HOME="$test_home" "$selftest/hermes/bin/hermes" --version)" \
    || die "self-test failed: bundled hermes --version"
  case "$version_output" in
    *"$selftest/hermes/hermes-agent"*) ;;
    *) die "self-test failed: hermes resolved the wrong project root: $version_output" ;;
  esac
  "$selftest/hermes/python/current/bin/python3.11" -c "import hermes_cli.main" \
    || die "self-test failed: bare interpreter cannot import hermes_cli (pth broken)"
  rm -rf "$selftest_root"
  trap - EXIT
}

print_bundle_size() {
  du -sh "$out" | awk '{print "[bundle-hermes] bundle size: " $1}'
}

bundle_is_reusable() {
  [ -f "$out/PIN" ] || return 1
  [ "$(cat "$out/PIN")" = "$commit" ] || return 1
  [ -x "$out/bin/hermes" ] || return 1
  [ -x "$out/python/current/bin/python3.11" ] || return 1
  [ "$("$out/python/current/bin/python3.11" -c 'import platform; print(platform.python_version())' 2>/dev/null)" = "$python_version" ] || return 1
  [ -d "$out/hermes-agent" ] || return 1
  [ -f "$out/hermes-agent/hermes_cli/web_dist/index.html" ] || return 1
}

# ---- the layout, one place (lot C8.5, fifth pass) ---------------------------
# The two steps that decide where the runtime's command, interpreter and
# source end up. The app reads that layout in one place
# (src-tauri/src/hermes_bridge/runtime_layout.rs), and its tests lay a tree
# out by calling these very steps (`--lay-out-only`), never by hand. (The
# bodies are not indented: their here-documents must start at column 0.)

# The uv-installed CPython under a fixed name, without its links.
place_python() {
pydir="$(find "$out/python" -maxdepth 1 -type d -name 'cpython-3.11*' | head -1)"
[ -n "$pydir" ] || die "uv did not install a cpython-3.11 runtime"
# Fixed name so the launcher needs no globbing (paths with spaces stay safe).
mv "$pydir" "$out/python/current"
py="$out/python/current/bin/python3.11"
[ -x "$py" ] || die "bundled python missing at $py"

# The Tauri bundler fails (opaquely: "failed to build app") on symlinked
# resources, so the bundle must contain none. Drop uv's version-alias link,
# the bin convenience links (the launcher execs python3.11 directly and
# hermes re-execs sys.executable), and dev-only pkgconfig/man trees whose
# files are links too.
find "$out/python" -maxdepth 1 -type l -delete
find "$out/python/current/bin" -type l -delete
rm -rf "$out/python/current/lib/pkgconfig" "$out/python/current/share"
}

# The venv's absolute-path leftovers removed, the bare interpreter taught
# the bundle's paths, and the relocatable launcher written.
lay_out_runtime() {
venv_sp="$(find "$out/hermes-agent/venv/lib" -maxdepth 1 -type d -name 'python3.*' | head -1)/site-packages"
[ -d "$venv_sp" ] || die "venv site-packages missing"
base_sp="$(find "$out/python/current/lib" -maxdepth 1 -type d -name 'python3.*' | head -1)/site-packages"
[ -d "$base_sp" ] || die "base site-packages missing"
pyver_dir="$(basename "$(dirname "$venv_sp")")"

# The venv's editable hooks and bin/ scripts encode absolute build-machine
# paths and are never executed at runtime (the launcher and the .pth below
# replace them). Removing venv/bin also keeps bundled_hermes_command off the
# venv-script candidate and on the relocatable launcher.
find "$venv_sp" -maxdepth 1 \( -name '*editable*' -o -name '_hermes*' \) -exec rm -rf {} +
rm -rf "$out/hermes-agent/venv/bin"

# Make the bare base interpreter resolve hermes + deps via relative paths.
rel_root="../../../../.."
cat > "$base_sp/hermes-bundle.pth" <<EOF
$rel_root/hermes-agent
$rel_root/hermes-agent/venv/lib/$pyver_dir/site-packages
EOF

# Never write .pyc into the signed bundle (it would break the signature seal).
cat > "$base_sp/sitecustomize.py" <<'EOF'
# Generated by scripts/bundle-hermes-runtime.sh. The bundle is code-signed;
# writing bytecode caches into it would invalidate the app's signature.
import sys

sys.dont_write_bytecode = True
EOF

log "precompiling bytecode (checked-hash)"
# Some shipped templates/vendored files don't compile; that only costs them
# the precompile (sitecustomize stops runtime writes), so don't fail the build.
"$py" -m compileall -q --invalidation-mode checked-hash "$out/hermes-agent" "$base_sp" >/dev/null 2>&1 || true

# No symlinks may survive anywhere in the bundle (Tauri bundler limitation,
# see above) — fail loudly here instead of opaquely at app-bundling time.
ensure_no_symlinks

# ---- launcher -----------------------------------------------------------------
mkdir -p "$out/bin"
cat > "$out/bin/hermes" <<'EOF'
#!/bin/sh
# Relocatable launcher for the bundled Hermes runtime. Everything resolves
# relative to this file, so the bundle works from /Applications, a renamed
# app, or a Gatekeeper-translocated path. Module resolution comes from
# hermes-bundle.pth inside the bundled interpreter, so re-execs of bare
# sys.executable (the gateway's launchd job) resolve identically.
here="$(cd "$(dirname "$0")/.." && pwd)"
exec "$here/python/current/bin/python3.11" -m hermes_cli.main "$@"
EOF
chmod +x "$out/bin/hermes"
}

# `--lay-out-only <out>`: only the two layout steps, over a tree that
# already holds `hermes-agent/` (with its venv) and `python/cpython-3.11*`
# (a stand-in for `uv python install`): what the app's tests build a
# bundled runtime with. Nothing is downloaded, signed or installed.
if [ "${1:-}" = "--lay-out-only" ]; then
  [ -n "${2:-}" ] || die "--lay-out-only needs the tree to lay out"
  out="$2"
  place_python
  lay_out_runtime
  log "laid out: $out"
  exit 0
fi

# Builds that skip this script still compile: build.rs creates a placeholder
# at the resources mapping (`ensure_bundled_hermes_dir`), and the app falls
# back to the managed on-device install when no launcher is present.

# ---- pins, read from the Rust source of truth -------------------------------
# Values may sit on the declaration line or (rustfmt) on the next line.
pin() {
  local name="$1"
  awk -v decl="const ${name}: &str =" '
    found && match($0, /"[^"]+"/) { print substr($0, RSTART + 1, RLENGTH - 2); exit }
    index($0, decl) {
      if (match($0, /"[^"]+"/)) { print substr($0, RSTART + 1, RLENGTH - 2); exit }
      found = 1
    }
  ' "$bridge_rs"
}
commit="$(pin HERMES_AGENT_INSTALL_COMMIT)"
tarball_sha256="$(pin HERMES_SOURCE_TARBALL_SHA256)"
tarball_url="$(pin HERMES_SOURCE_TARBALL_URL)"
[ -n "$commit" ] || die "could not read HERMES_AGENT_INSTALL_COMMIT from $bridge_rs"
[ -n "$tarball_sha256" ] || die "could not read HERMES_SOURCE_TARBALL_SHA256 from $bridge_rs"
[ -n "$tarball_url" ] || die "could not read HERMES_SOURCE_TARBALL_URL from $bridge_rs"
log "pin: $commit"

work="$out_parent/work"
if bundle_is_reusable; then
  log "using cached Hermes bundle for pin: $commit"
  ensure_no_symlinks
  # Always sign restored binaries with the currently imported Developer ID cert.
  sign_macho_files
  run_self_test
  print_bundle_size
  log "done: $out"
  exit 0
elif [ -e "$out" ]; then
  log "cached Hermes bundle is missing required files or has a stale pin; rebuilding"
fi

# ---- uv ----------------------------------------------------------------------
rm -rf "$out" "$work"
mkdir -p "$work"
# No curl-pipe-sh here, deliberately: this script runs in release CI after the
# Developer ID certificate is imported, so fetching an unpinned remote
# installer would hand keychain-adjacent execution to whoever controls (or
# intercepts) that URL. Homebrew installs are checksum-verified by the
# formula, and GitHub's macOS runners ship brew.
uv_cmd="$(command -v uv || true)"
if [ -z "$uv_cmd" ] && command -v brew >/dev/null; then
  log "uv not found; installing via Homebrew (checksummed)"
  brew install --quiet uv >/dev/null
  uv_cmd="$(command -v uv || true)"
fi
[ -n "$uv_cmd" ] || die "uv is required: install it via 'brew install uv' or https://docs.astral.sh/uv/"
log "uv: $($uv_cmd --version)"

# Downloading the pinned source used to be a bare `curl -LsSf`, with neither
# credentials nor retries. GitHub's anonymous rate limit is shared across the
# whole hosted-runner IP pool, so a busy hour answers 429 -- which is exactly
# what happened during the v1.44.1 release: three jobs pulled the same tarball
# within seconds, Windows failed loudly and this leg failed silently, shipping
# a macOS app with a placeholder where the runtime should be.
#
# Two fixes. Authenticate the first hop when a token exists (the 429 comes from
# github.com's own anti-scraping response, and an authenticated request is
# billed per token instead of per IP; the header is dropped across the redirect
# to codeload, which is correct and irrelevant here). And retry regardless: a
# rate limit is transient by definition.
fetch_tarball() {
  url="$1"
  dest="$2"
  token="${GITHUB_TOKEN:-${GH_TOKEN:-}}"
  auth_args=""
  if [ -n "$token" ]; then
    auth_args="--header"
    log "downloading with an authenticated request"
  else
    log "no GITHUB_TOKEN in the environment: downloading anonymously, which is rate limited"
  fi

  attempt=1
  # A shared runner shares its address with many others; a 429 from the
  # tarball host can last minutes, so the tail of this list is long.
  for delay in 0 5 15 45 90 180 300; do
    [ "$delay" -eq 0 ] || { log "retrying the download in ${delay}s (attempt $attempt)"; sleep "$delay"; }
    if [ -n "$auth_args" ]; then
      curl -LsSf --header "Authorization: Bearer $token" "$url" -o "$dest" && return 0
    else
      curl -LsSf "$url" -o "$dest" && return 0
    fi
    status=$?
    log "download attempt $attempt failed (curl exit $status)"
    attempt=$((attempt + 1))
  done
  die "could not download the Hermes tarball after $((attempt - 1)) attempts"
}

# ---- source checkout, integrity-pinned ---------------------------------------
log "downloading hermes-agent@$commit"
fetch_tarball "$tarball_url" "$work/hermes-agent.tar.gz"
actual_sha256="$(shasum -a 256 "$work/hermes-agent.tar.gz" | awk '{print $1}')"
[ "$actual_sha256" = "$tarball_sha256" ] || die "tarball sha256 mismatch: expected $tarball_sha256, got $actual_sha256"
tar -xzf "$work/hermes-agent.tar.gz" -C "$work"
unpacked="$(find "$work" -maxdepth 1 -type d -name 'hermes-agent-*' | head -1)"
[ -n "$unpacked" ] || die "tarball did not contain a hermes-agent directory"
mkdir -p "$out"
mv "$unpacked" "$out/hermes-agent"

# Fork patch: fix the plugins/cron sys.path shadow that 500s the Routines page.
# See scripts/patch-hermes-cron-shadow.sh for the full root-cause writeup. Runs
# before the web-UI build so a stale checkout can never ship the bug.
"$root/scripts/patch-hermes-cron-shadow.sh" "$out/hermes-agent"

# Fork patch: accept the Windows webview origin (http://tauri.localhost) on
# WebSocket upgrades. See scripts/patch-hermes-ws-origin.sh for the writeup.
"$root/scripts/patch-hermes-ws-origin.sh" "$out/hermes-agent"

# Fork patch: a HERMES_HOME of its own names a gateway service of its own, so
# the app never takes over another Hermes' launchd job or Windows task. See
# scripts/patch-hermes-service-label.sh for the writeup.
"$root/scripts/patch-hermes-service-label.sh" "$out/hermes-agent"

# Dev-only weight the runtime never imports. Conservative on purpose: web/ and
# ui-tui/ stay (hermes resolves them relative to its project root), and apps/
# stays until the dashboard build because Hermes 0.19 web imports apps/shared.
# They are small without node_modules, which we never ship.
for prune in tests website .github; do
  rm -rf "$out/hermes-agent/$prune"
done

hermes_license_files="$(find "$out/hermes-agent" -type f \( \
  -name 'LICENSE' -o -name 'LICENSE.*' -o \
  -name 'NOTICE' -o -name 'NOTICE.*' -o \
  -name 'COPYING' -o -name 'COPYING.*' \
\) | sort)"
[ -f "$out/hermes-agent/LICENSE" ] || die "hermes-agent LICENSE missing from pinned tarball"
[ -n "$hermes_license_files" ] || die "no Hermes license or notice files found"
mkdir -p "$out/third_party_notices"
{
  printf 'Third-party notices for bundled Hermes runtime\n\n'
  printf 'Hermes Agent source: %s\n' "$tarball_url"
  printf 'Hermes Agent commit: %s\n\n' "$commit"
  printf 'Preserved upstream license and notice files:\n'
  while IFS= read -r license_file; do
    printf -- '- hermes-agent/%s\n' "${license_file#$out/hermes-agent/}"
  done <<<"$hermes_license_files"
} > "$out/third_party_notices/THIRD_PARTY_NOTICES.txt"

# The tarball has no prebuilt dashboard assets — on-device installs build them
# in the "node-deps" stage. Build them here instead (vite outputs to
# hermes_cli/web_dist per web/vite.config.ts) and drop node_modules afterwards.
# The build also stamps the staleness sentinel (.vite/manifest.json) with a
# fresh mtime, so _web_ui_build_needed() stays false at runtime — without it
# the dashboard would try to npm-install and rebuild INSIDE the signed app
# bundle on first launch (breaking the signature, and clean Macs have no node).
command -v npm >/dev/null || die "npm is required to prebuild the dashboard web UI"
log "prebuilding dashboard web UI"
web_log="$work/web-build.log"
if ! (cd "$out/hermes-agent/web" && npm ci --no-audit --no-fund && npm run build) >"$web_log" 2>&1; then
  tail -40 "$web_log" >&2
  die "web UI build failed (full log: $web_log)"
fi
# npm workspaces (root package.json lists web/, ui-tui/, apps/*) hoist the
# install to the REPO ROOT, so pruning web/node_modules alone leaves a root
# node_modules full of .bin symlinks — which the no-symlinks gate below
# rejects. None of it is needed at runtime: the dashboard serves the
# prebuilt web_dist, and the Node TUI is an interactive-terminal surface
# June never launches.
rm -rf "$out/hermes-agent/node_modules" \
  "$out/hermes-agent/web/node_modules" \
  "$out/hermes-agent/ui-tui/node_modules" \
  "$out/hermes-agent/apps"
[ -f "$out/hermes-agent/hermes_cli/web_dist/index.html" ] || die "web_dist missing after build"

# ---- relocatable CPython + hash-verified deps --------------------------------
log "installing standalone CPython $python_version"
UV_PYTHON_INSTALL_DIR="$out/python" UV_PYTHON_INSTALL_BIN=0 UV_NO_CONFIG=1 \
  "$uv_cmd" python install "$python_version" >/dev/null \
  || die "uv $("$uv_cmd" --version) cannot install CPython $python_version: upgrade uv (brew upgrade uv)"
place_python
installed_python="$("$py" -c 'import platform; print(platform.python_version())')"
[ "$installed_python" = "$python_version" ] \
  || die "bundled CPython is $installed_python, scripts/hermes-runtime-pins.env pins $python_version"

log "installing python deps (uv sync --extra all --locked)"
# Same tiers as install.sh "python-deps": the hash-verified lockfile sync
# first; when the shipped lockfile is out of sync with pyproject (it is at
# the current pin — install.sh hits the identical fallback on-device), fall
# back to resolving the curated [all] extra from PyPI.
(
  cd "$out/hermes-agent"
  export UV_PROJECT_ENVIRONMENT="$out/hermes-agent/venv"
  export UV_NO_CONFIG=1
  export UV_PYTHON_INSTALL_DIR="$out/python"
  if ! "$uv_cmd" sync --extra all --locked --python "$py" >/dev/null 2>&1; then
    log "lockfile sync unavailable; falling back to: uv pip install -e .[all]"
    "$uv_cmd" pip install -p "$out/hermes-agent/venv" -e ".[all]" >/dev/null
  fi
)

lay_out_runtime

# ---- signing ------------------------------------------------------------------
# Notarization rejects any unsigned Mach-O inside the app. Sign every binary
# (interpreter, dylibs, extension modules) with the hardened runtime; the
# outer app signature then seals the rest of the tree as resources.
sign_macho_files

# Stamp the bundle with its source pin. build.rs compares this against the
# pins in hermes_bridge.rs and evicts a stale bundle (built before a pin
# bump) instead of letting it ship silently from a developer machine.
printf '%s\n' "$commit" > "$out/PIN"

# ---- self-test: prove relocatability from a moved path with a space -----------
run_self_test

rm -rf "$work"
print_bundle_size
log "done: $out"
