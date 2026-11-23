# Editor essays of `subrosa-code acp`

The independent audit's essays of lot C8.7 (Sub Rosa as an editor's ACP
agent), kept here and played by hand. Each one is an editor's side of the
real `subrosa-code acp`, the real runtime (`hermes acp`) under its real
macOS jail, and a played model
(`src-tauri/tests/fixtures/code_guard_backend.py`, scenario `cmds`).

## Not in CI

They need what no CI runner here has: the Hermes dev runtime that
`pnpm tauri:dev` installs and the macOS jail. The unit tests of
`src-tauri/src/code/cli/acp_engine/` run in CI; these essays do not.
Play them by hand whenever a change touches the engine (`acp_engine/`, the
CLI's sweep, the trust stores, the budget), and at a lot's closing gate.
`e15` (a terminal run must not take an editor session's processes) and
`e13c` (the session's budget across a restart) need a real binary: they are
held here alone.

## Play them

They are free. The model is played and nothing leaves the machine. The key
is a fake given to the facade alone, and no keychain is read.

```sh
pnpm tauri:dev    # once, for the dev runtime
cargo build --manifest-path src-tauri/Cargo.toml --features code-cli --bin subrosa-code
python3 -I scripts/acp-engine-essays/run.py              # all of them
python3 -I scripts/acp-engine-essays/run.py e15_cli_run_sweep e09c_control
```

- `ACP_ESSAYS_BIN` names another binary. The default is
  `src-tauri/target/debug/subrosa-code`.
- `ACP_ESSAYS_CACHE` is where cases and `.out` files go. The default is
  `~/Library/Caches/subrosa-acp-essays`.
- `ACP_ESSAYS_TMP` is the TMPDIR. The default is `/tmp/srx/acp-essays/tmp`.

`run.py` prints one line per essay and exits non-zero on any failed check,
except the two that the bench itself cannot meet. Those two are listed in
`KNOWN`, with why.
