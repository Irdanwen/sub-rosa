#!/usr/bin/env python3
"""Plays every editor essay of `subrosa-code acp` (lot C8.7), one at a time.

Free: the model is played (`code_guard_backend.py`, scenario `cmds`), the
key is a fake given to the facade alone, no keychain is read. It needs the
dev runtime (`pnpm tauri:dev` once) and a build of the binary:

    cargo build --manifest-path src-tauri/Cargo.toml --features code-cli --bin subrosa-code
    python3 -I scripts/acp-engine-essays/run.py [e15_cli_run_sweep ...]

`ACP_ESSAYS_BIN` names another binary. Each essay writes its checks to
`$ACP_ESSAYS_CACHE/<essay>.out`; this prints one line per essay and exits
non-zero when a check fails that is not one of the two the bench itself
cannot meet (KNOWN, with why).
"""
import json
import os
import subprocess
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, HERE)
from bench import CACHE  # noqa: E402

# Checks the bench cannot meet, the engine being right.
KNOWN = {
    # The jail refuses a path out of the folder even once the rules'
    # question is approved: the approval is not the jail's.
    "e05_approvals": {"P5 approved once ran"},
    # The command asked about and refused never ran; e08b shows the same
    # connection refused when it does run.
    "e08_egress_nosandbox": {"[sandboxed] a direct connection is refused"},
}

ESSAY_LIMIT_S = 1500


def main() -> int:
    wanted = sys.argv[1:] or sorted(f[:-3] for f in os.listdir(HERE) if f[0] == "e" and f.endswith(".py"))
    unexpected = 0
    for essay in wanted:
        env = {k: v for k, v in os.environ.items() if k != "SUBROSA_DEV_API_KEY"}
        env.update(GIT_EDITOR="true", GIT_PAGER="cat", GIT_TERMINAL_PROMPT="0")
        try:
            subprocess.run(
                [sys.executable, "-I", os.path.join(HERE, essay + ".py")],
                stdin=subprocess.DEVNULL,
                stdout=subprocess.DEVNULL,
                stderr=subprocess.DEVNULL,
                env=env,
                timeout=ESSAY_LIMIT_S,
                check=False,
            )
        except subprocess.TimeoutExpired:
            print(f"{essay}: did not end within {ESSAY_LIMIT_S} s")
            unexpected += 1
            continue
        try:
            last = open(os.path.join(CACHE, essay + ".out"), encoding="utf-8").read().strip().splitlines()[-1]
            summary = json.loads(last)
        except (OSError, IndexError, ValueError):
            print(f"{essay}: no summary")
            unexpected += 1
            continue
        failed = set(summary["failed"])
        surprise = failed - KNOWN.get(essay, set())
        unexpected += bool(surprise)
        print(f"{essay}: {summary['checks']} checks, failed {sorted(failed) or 'none'}"
              + (f", unexpected {sorted(surprise)}" if surprise else ""))
    return 1 if unexpected else 0


if __name__ == "__main__":
    sys.exit(main())
