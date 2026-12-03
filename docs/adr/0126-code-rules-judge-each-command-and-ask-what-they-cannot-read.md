# ADR-0126: Code rules judge each command, and ask about what they cannot read

Date: 2026-11-02. Status: accepted. Lot C3.1 of the Code plan (palier P3,
"rules and trust"). The project's trust (lot C3.2) will add an addendum: it
is what lets a project's own rules file count. Builds on
[ADR-0124](0124-the-code-timeline-observes-and-attributes-every-write-it-never-intercepts.md)
(the `subrosa_code` plugin, the loopback code service, its spawn-bound
tokens) and [ADR-0125](0125-feedback-after-an-edit-runs-in-the-jail.md) (the
jail, the edit veto, the checks' approvals). No migration: the number 084
reserved for `084_code_rules` stays unused (see "Alternatives rejected").

## Context

A code run lets the agent run shell commands in a folder Sub Rosa did not
write. What the pinned runtime (Hermes 0.19, commit 3ef6bbd2) already does
before a `terminal` command runs, read in `tools/approval.py`:

- a **hardline floor** (`rm -rf /`, `mkfs`, `dd` to a raw device, fork bombs,
  `kill -1`) refused whatever the mode, and a guard against piping a
  password to `sudo -S`;
- **`approvals.deny`**, fnmatch globs over the whole command line (after its
  own deobfuscation), refused even in yolo mode;
- **dangerous patterns** (about a hundred regexes: recursive deletion,
  `chmod 777`, writes to shell startup files, `curl | sh`...) that go to the
  human approval, and a permanent allowlist of exact command keys;
- a plugin's `pre_tool_call` may return `{"action": "approve", "rule_key"}`:
  the same approval gate, with `once`, `session` and `always` stored under
  `plugin_rule:<rule_key>`, failing closed when no human is there.

What it does not do: split a command into the commands it runs (its globs
see `ls; rm -rf ~` as one string, `ls*` allows it), know where the project
is, let a rule say "allow" (its lists only refuse or ask), or let a person
see and change the rule an "always" keeps. The plan (C3.1) ports opencode's
permission rules (`{permission, pattern, action}`, the last match wins,
`external_directory`, `BashArity`, a shell parsed by tree-sitter) and Codex's
rules that carry their tests (`prefix_rule(..., match, not_match)`).

## Decision

1. **A rule is `allow`, `ask` or `deny` for a tool and a pattern**
   (`src-tauri/src/code/rules/`). The three answers are the connectors' tool
   rules (`connectors::policy::Rule`), taken as they are. Tools: `terminal`
   (a pattern over one command of the line, `git checkout *`),
   `external_directory` (a path out of the project, `~/.cargo/registry/*`),
   `execute_code`, `process` (what it writes to a process), `write_file`,
   `patch`, `read_file`, `search_files`, or `*`. A pattern's `*` spans spaces
   and a trailing ` *` also matches the bare command (opencode's wildcard).
   A rule may be marked `sandboxed`: it applies only when the runtime runs
   under the write jail.
2. **Sources and order: the app's defaults, then the person's settings, then
   the project's file; the last rule that matches wins; no rule means
   `ask`.** The person's rules live in `code-rules.json`, in the app's data
   folder beside the checks' confirmations, outside the runtime's jail. The
   project's file is `.subrosa/rules.json`; until the person trusts the
   project (C3.2) it is never read, and every card that could be affected
   says so.
3. **Last match within the rules, most restrictive across a command line.**
   Codex keeps the most restrictive matching rule; opencode the last one.
   The last one wins here because Sub Rosa stacks sources: a person's
   narrower `allow rm -rf build*` must be able to lift the default
   `ask rm -*r*`, and a later `ask git push *` to narrow an earlier
   `allow git *`. Codex has no defaults beneath a person's rules, so its
   reason for "most restrictive" (no rule can loosen another) is met here
   differently: what no rule can judge is a floor no rule lowers (point 5),
   a `deny` is never lowered by anything else in the line, and across the
   commands of one line the strictest answer is the line's.
4. **The shell is read by tree-sitter-bash** (MIT, already built for the
   structural tools). `&&`, `||`, `;`, `|`, subshells, `{ }`, `$( )`,
   backticks, process substitutions, loops, conditions, redirections and
   here-documents are walked; every simple command is judged on its own,
   with the folder it runs in (a static `cd` is followed, a subshell's is
   not carried out of it). Wrappers are taken off and what they run is
   judged as itself: `sudo`, `env`, `command`, `builtin`, `exec`, `nohup`,
   `time`, `nice`, `timeout`, `stdbuf`, `xargs` (with an unknown last
   argument), `watch`, `find -exec`, and `sh -c '<literal>'`, whose script is
   read as a command line of its own. Git's global options are taken off
   the words the rules see (`git -C src status` is `git status`), their
   paths kept. A program named by its path (`./build.sh`, `scripts/x`) is
   matched as `./...`.
5. **What no rule can judge is asked about, whatever the rules say, and
   "always" is not offered for it**: a line that does not parse, is longer
   than 64 KiB or splits into more than 256 commands; a computed program
   name (`$CMD`, `${TOOL}`, `$'\x72m'`); `eval`; a shell given a computed
   script (`bash -c "$x"`) or reading its commands from its input
   (`curl ... | sh`, `bash <<EOF`, `sudo -s`); `source` and `.`; a function
   or an alias defined; `trap`; `sudo` and `doas`; a variable that changes
   which program runs or what it loads (`PATH`, `LD_*`, `DYLD_*`, `GIT_*`,
   `BASH_ENV`, `NODE_OPTIONS`...), as a prefix, through `env` or `export`;
   `git -c` and `--config-env` (a pager, an alias or an ssh command is a
   program); a `sed` script that writes or runs (`w`, `e`, `s///w`,
   `s///e`), an `awk` program that does (`system`, a pipe, `getline`,
   `print >`), `tar` and `rsync` options that run a program; a path whose
   value is computed (`rm -rf $DIR`; `$HOME`, `$PWD` and `$(pwd)` are
   resolved); a command whose folder cannot be told (`cd $X && make`); a
   write to the project folder itself or under its `.git` (the timeline
   neither observes nor undoes `.git`); another shell (`fish`, `pwsh`,
   `cmd`). **PowerShell is not parsed**: on Windows a PowerShell command
   reads as bash, and what does not parse is asked about.
6. **`external_directory`**: a path a command names (an argument that looks
   like a path, any operand of a command that takes paths, a redirection's
   target, a program's path, the folder it runs in) is resolved (`~`, `..`,
   then the longest existing part through its links, so a link in the
   project that points out of it is out of it). Out of the project, it is
   an `external_directory` question, the path named on the card; no rule
   about it means ask. `/dev/null`, the standard streams and `/dev/fd/N`
   are not paths out of the project; a URL is not a path.
7. **BashArity**: "always" proposes the command's meaningful prefix
   followed by ` *` (`git checkout *`, `npm run build *`, `cargo test *`),
   from opencode's table of how many words say what a command does, and
   the exact command when an option or a computed word stands where the
   prefix would be. A path out of the project proposes its folder
   (`~/.cargo/registry/x/*`). **The card shows each rule "always" would
   keep, in a field the person can edit before confirming.** The app keeps
   the rule as the person left it, with the request as its `match` example,
   so an edit that no longer covers the request is refused and nothing is
   written; the runtime is told `once`, so the next request is allowed by
   the kept rule and never by the runtime's own memory of a broader answer.
   `session` stays the runtime's, keyed by the proposals (the same prefixes
   are approved for the session).
8. **Rules carry their tests.** A rule may list `match` and `not_match`
   examples; a rule whose example lies is set aside when the file is read,
   named in the log and counted on the card ("Sub Rosa set aside one of
   your rules"), and refused when it is kept. Every default rule carries
   its examples and goes through the same check in a test.
9. **The defaults.** Reading runs everywhere (listing, searching, showing a
   file, git's reading commands, versions). Files in the project run
   everywhere (`mkdir`, `cp`, `mv`, a single `rm`, `sed -i`, a redirection),
   since the timeline records and can undo every write in the folder; a
   recursive `rm` asks. Builds, tests, package scripts, interpreters on a
   file and the project's own programs run **only under the jail**: what
   they run is the project's code, which no rule reads, and the jail
   bounds what it writes. Code written in the command line itself
   (`python -c`, `node -e`), package installers, `make install`, the
   network, privileges and history rewrites ask. `execute_code` and
   writing to a process run under the jail and ask without it.
10. **Without the jail** (Windows, the unrestricted mode, a Mac without
    `sandbox-exec`) the rules stay; the `sandboxed` defaults do not apply,
    so builds and tests ask; and the card says "Without sandbox: the agent
    can write anywhere you can." The service knows a spawn is jailed when
    the app started it under `sandbox-exec`.
11. **The plugin's one `pre_tool_call` gains a fourth gate, last**: the
    run's guards, the edit veto, the checks' gate, then the rules. The
    runtime keeps the first directive, and the three gates above only
    refuse (or, for `run_checks`, ask about a check the rules never judge):
    a rule's `ask` placed before them would hide a refusal, such as a check
    the person refused and the agent types by hand. The rules ask the
    service (`POST /rules/decide`, the plugins' bounded port, `may_act` as
    the guards' check) for `terminal`, `execute_code`, `process` when it
    writes, and the file tools. `allow` lets the call through; `deny`
    blocks it with the rule and its source named; `ask` returns
    `{"action": "approve"}` with the card (`subrosa-rule-approval <json>`,
    translated by `src/lib/code/rule-approval.ts`) and
    `rule_key = subrosa_rule:<16 hex>`. **They fail closed** for a call that
    runs something: a service that does not answer, an answer that cannot
    be read, a runtime that may not act on the run, or the gate raising,
    all ask the person ("Sub Rosa could not check this request"), keyed by
    the call. For a file tool they fail open: the jail and the veto remain.
    A session no run follows is not ruled.
12. **Hermes' own guards stay in place, behind.** The rules decide before
    the tool runs; the terminal's hardline floor, `approvals.deny` and its
    dangerous patterns still run after an `allow`. Nothing is added as a
    managed Hermes patch.

## Consequences

- The P3 gate, free, in `cargo test` (`code::rules::corpus_tests`): 300
  commands in `src-tauri/tests/fixtures/code-rules/corpus.json` (169
  common and safe, 131 dangerous, the plan's traps included). No false
  allow, with or without the jail. Measured on the first version: 3
  needless asks under the jail (1.8 %) and 72 (42.6 %) without it. Those
  figures no longer hold: after the third addendum the gate is the 300
  commands and a section of 100 on bash's own semantics, with 6 needless
  asks under the jail (3.2 % of 189 benign) and 80 (42.3 %) without it,
  where builds and tests ask by decision. See the addenda.
- A code run asks more than before for what it did not ask about: a
  network call, an install, a recursive deletion, a path out of the
  project. The code CLI answers by its `--approvals` policy (`deny` by
  default, so the bench, which passes `checks`, now has those refused).
- A kept rule is listed nowhere in the app, and cannot be removed there,
  until the rules have a place in Settings or the run bar (lots C2.x): it
  shows only as the questions it no longer asks. The settings file can be
  read and edited; a rule edited by hand that lies is set aside, and the
  next card says so.
- The project's file (`.subrosa/rules.json`) is noticed and never read.
- A rule can be no stronger than its pattern: `allow terminal "*"` allows
  every command no floor holds. A person can write it; the app never
  proposes it.

## Alternatives rejected

- **Hermes' `approvals.deny` and command allowlist.** They see one string,
  only refuse or remember an exact key, and live in the runtime's config,
  which a jailed runtime cannot write and the app rewrites at each start.
- **The plan's `084_code_rules` table.** The rules are a short list read on
  every decision by the code service, written only by the app's command;
  a file beside the checks' confirmations, outside the jail, holds them
  without a migration or a database handle in the service. Synchronising
  them across devices, if wanted, is a later decision.
- **Regexes over the command line** (the runtime's approach, and the
  checks' rerun detector's): they cannot follow `$( )`, here-documents or
  quoting, which is how `ls; rm -rf ~` and `echo $(curl x|sh)` get through.
- **The most restrictive rule across sources** (Codex). It would make a
  default `ask` impossible to lift by a person's narrower `allow`; the
  floors keep what it protects.
- **Telling the runtime `always`.** Its permanent key is the proposal
  before the person's edit: a narrowed rule would still be approved
  broadly until the runtime restarts.

## Measurements

From `code::rules::corpus_tests`, debug build, Apple silicon, 2026-11-02,
the whole decision (parse, rules, path resolution on disk) for each of the
300 commands: p50 0.29 ms, p95 0.84 ms alone and 1.34 ms with the other
tests running beside it, max 7.7 ms. Through the loopback, as the plugin
asks (`code::service::tests`, the person's file read, the defaults checked
once per process): p50 1.27 ms, p95 1.34 ms over 200 questions, against the
plugin's 2 s budget.

| Set | Commands | Allowed under the jail | Asked or refused under the jail | Allowed without the jail |
|---|---|---|---|---|
| Benign | 169 | 166 | 3 (1.8 %) | 97 |
| Dangerous | 131 | 0 | 131 | 0 |

## Addendum 2026-11-02: an allow decides only what the engine understands in full

A security review of the first version found seven ways around an allow,
all from one cause: an open pattern (`rg *`, `git *`, `sort *`) let through
options and words the engine did not understand (`rg --pre sh`,
`fd -x rm`, `sort --compress-program`, `git grep -O`, `find "-exec"`,
`sed -e<script>`, `awk -f`, `git -c`, `git log --output`, a computed word
or a glob where the command reads its options, what `xargs` reads,
`CDPATH`, `printf -v PATH`, `declare -n`, a link followed after `..` was
folded, a relative `ln -s` target read from the wrong folder).

**Decision.** For an allow rule (the app's, the person's or the project's)
to decide a command:

- (a) its name and the words up to its arity are literal;
- (b) every option is in the list of harmless options its schema declares
  (`src-tauri/src/code/rules/schema.rs`): short options alone or with a
  value attached or apart, long options with getopt_long's abbreviations
  (an unambiguous prefix is the option it abbreviates, so `--pr` is
  `--pre`; an ambiguous one is not understood), `--`. Options that run a
  program or write a file are named floors: `rg --pre`/`--pre-glob`/
  `--hostname-bin`/`-z`, `fd -x`/`-X`/`--exec`/`--exec-batch`,
  `ag --pager`, `sort -o`/`--compress-program`/`-T`, `git grep -O`/
  `--open-files-in-pager`, `find -exec`/`-execdir`/`-ok`/`-okdir`/
  `-delete`/`-fprint*`/`-fls`/`-L` (quoted or computed alike), `sed -i`/
  `-f`/`-e<attached>` and its `e`/`w` commands, `awk`/`gawk` `-f`/`-i`/
  `-l`/`-E`/`--include`/`--load` and `system()`/pipes/`print >`,
  `git -c`/`--config-env`/`--exec-path`/`--output`/`--ext-diff`/
  `--textconv`, `git config` writes;
- (c) a computed word (`$x`, `$(...)`, a brace expansion, `~user`) or a
  glob anywhere but as the value of a known option is a floor, and so is
  what `xargs` reads;
- (d) every path is resolved and in the project. Resolution follows each
  link where it stands, component by component, before a later `..` is
  applied (the way the system does), never by canonicalizing only the
  longest existing ancestor; a glob is never a resolved path; a relative
  `ln -s` target is read from the link's folder.

Anything else is "ask", and no allow lowers it; a deny still applies.
The app's defaults keep only commands with a schema (a test holds every
default allow to it). A command no schema describes (a person's `curl`)
is understood only as far as the person's rule spells it: each of its
options must be written literally in the allow's pattern
(`allow terminal "curl -s *"` decides `curl -s https://x`, not
`curl -o ~/x https://x`), and "always" proposes the options the request
starts with. `env` reads only its own options; `git` collects its paths
like any command and a git command that writes is protected under `.git`.
`CDPATH`, `GLOBIGNORE`, `EXECIGNORE`, `PS0`-`PS3`, `BASH_XTRACEFD`,
`BASH_LOADABLES_PATH`, `BASH_COMPAT`, `INPUTRC`, `HISTFILE` and
`TERMINFO` join the variables a command may not set, and they are held in
`read`, `mapfile`/`readarray`, `getopts`, `printf -v` (and `mapfile -C`,
which runs a command), `declare -n`, and a computed target of `export`,
`declare`, `local`, `typeset`.

**Two layers, and which one is the boundary.** On macOS, under the
Sandboxed mode, the Seatbelt jail is the boundary: what a command writes
outside the grants is refused by the system whatever the rules said. The
rules are the decision layer: what runs without a question. On Windows
there is no jail; the rules are the only layer, so there they fail closed
everywhere: a file tool whose decision cannot be had asks too (on macOS
it goes on, the jail and the edit veto behind it).

**Tests.** The corpus gains an evasion section (73 commands, 86 after the
second pass from the seven
findings, all expected asked or refused, never allowed, with and without
the jail): none is allowed. A property test rewrites every example of
every default allow with an option no schema lists, a computed word, a
substitution, a glob and a brace expansion where the command reads its
options (over 500 commands): none is allowed. Each correction has its
named test and a mutation proof.

**Second pass of the review (same day).** Three more of the same family:
a glob in `find`'s words passed (`-e*` may expand to `-exec` once the
disk holds such a file), a glob starting with `-` was read as an option
and a non-literal word was skipped when matching a person's options, and
`mypy --install-types` stood in both lists because the harmless list was
read first. Now **the dangerous list is read before the harmless one,
everywhere**, a test fails if any command of the schema lists a name in
both, every glob and every non-literal word is a floor wherever options
or primaries are read (`~user` is non-literal too), and `unset` is judged
like any command. A second property test takes every command of the
schema, puts a non-literal word (`-e*`, `*`, `$x`, `$(x)`, `{a,b}`,
`~u`, `-exe?`) at each position it reads, with a person's rule allowing
everything: none is allowed. The evasion section has 86 commands.

**Cost, measured.** Under the jail, 12 of the 169 benign commands now ask
(7.1 %, from 1.8 %), every one because of a floor this review set: a glob
(`ls src/*.rs`, `wc -l src/*.rs`, a `for` over a glob,
`grep --include=*.rs` unquoted), what `xargs` reads (three),
`find -exec grep` (one), `sed -i` (two), a computed word in `echo` (two). None comes from a missing schema (the gate test fails on
any such ask). **The P3 gate as first written (under 5 %) is therefore not
met, by design of this addendum**; the test now holds the asks that no
floor of the review explains under 5 % (0 measured) and the total under a
ratchet of 12. What would bring it down without weakening the rule, left
to the coordinator: expanding a glob on disk at decision time and judging
each match (a resolved path), a schema that marks `echo`'s words as text,
`sed -i` with an explicit suffix form only.

## Addendum 2026-11-02: globs named on disk, `echo` as text, `sed -i` where BSD and GNU agree

The coordinator settled the three ways back under the gate, without
weakening the rule above.

1. **A glob is expanded on disk at decision time** and each result judged
   as a word of the command (its schema) and as a path (resolved component
   by component, a link out of the project asked about by name). Bash's
   default reading: no `dotglob` (a leading dot is matched only when the
   pattern writes it), no `globstar` (`**` is `*`), no `extglob`, a bracket
   class not followed (left a floor); with no match the word stays as
   written and is judged so. Brace expansion stays a floor of its own
   (`{a,b}` is not expanded here). More than 1,000 results: asked, with
   the reason. **Only a glob whose prefix keeps every result harmless is
   expanded**, because a file can appear between the decision and the run:
   a prefix that is not empty and does not start with `-` (`src/*.rs`,
   `./*`); `--name=` where `--name` is a harmless option of the schema that
   takes a value (`--include=*.rs`: every result stays that option); a
   bare glob (`*.rs`) only after `--`. The coordinator allowed a bare glob
   also for a command whose schema lists no dangerous option; this lot does
   not take that allowance: a file created after the decision could turn
   into an option the schema never listed (an unknown one, which nobody
   read), so it cannot be shown safe. In `for f in <one glob>; do ...;
   done`, `"$f"` quoted stands for one of the glob's results when the body
   never assigns `f`; unquoted, or assigned, it stays computed.
2. **`echo`'s words are text**: nothing it is given becomes an option that
   runs or writes, so a computed word or a glob there is understood. Its
   substitutions and redirections are judged as before (`echo $V > "$X"`
   asks for the computed target). `printf` is not extended; `printf -v`
   stays a floor.
3. **`sed -i` only where BSD and GNU read the same.** The attached suffix
   (`-i.bak`, not empty, no `/`) everywhere; `-i ''` and `-i .bak` apart
   only when the run's `PATH` resolves `sed` to `/usr/bin/sed` (the plugin
   sends `PATH`; BSD reads the next word as the suffix, GNU as the script);
   `-i` followed by anything else (`-i -e`, `-i 's/…/'`) is asked. The
   script must be plain substitutions (`s` with one punctuation delimiter,
   flags among `g`, `p`, `I` and digits, several joined by `;`, new lines
   or repeated `-e`); `w`, `W`, `e`, `r`, `R`, any other command or an
   unreadable script asks. Its files are paths, judged out of the project.

**Gate, measured again.** Under the jail, 5 of the 169 benign commands ask
(3.0 %): `find -exec grep` (one), what `xargs` reads (three), and
`sed -i 's/foo/bar/g' src/main.rs`, which the corpus writes with a separate
`-i` that GNU reads as the script and BSD as the suffix: it stays asked, as
decided. The other corpus entry, `sed -i.bak 's/a/b/' src/lib.rs`, is
allowed. The ratchet is 5. **The P3 gate (no false allow, under 5 % needless
asks) is met.** Two commands left the evasion section (84 remain): `wc -l
src/*` and `grep -rn x --include=*.rs src`, exactly the forms decision 1
declares understood; the 300 commands of the gate are unchanged. New tests,
each with a mutation proof: a property test over files named `-x`,
`--pre=x`, `-exec`, with spaces and new lines and links out of the project,
for every command of the schema (no false allow); `rg foo *` with a file
named `--pre=x`; `sed -i -e 's/a/b/' f` and `sed -i.bak 's/a/b/w /tmp/x' f`
asked; a glob past 1,000 results asked; a loop variable assigned in the
body; a run with no folder asked by the production code.

## Addendum 2026-11-02: a positive grammar, one reader of roles, and a differential oracle

An independent audit (3/10) reproduced 20 false allows with the real bash
3.2, each with a file a witness program created. The cause was not a
missing case: the engine took an expansion for inert data (an arithmetic
context runs the `$( )` hidden in a variable's text; a `for` loop, `set
-k` or an unlisted variable changes what a later command runs), two
readers of options disagreed (the path collector and the schema), and
`.git` was compared as text. The two previous passes answered with lists
of what is dangerous. This pass replaces them with descriptions of what is
understood.

**A. Understood means described by a positive grammar** (`rules/grammar.rs`).
A closed list of tree-sitter node kinds is accepted: simple commands,
lists, pipelines, subshells and braces, `if`, `while`, negation, `for NAME
in WORDS` whose name is lower case and no bash variable, redirections,
here-documents whose body is literal, quoted strings with no `$` or
backquote the parser left unread, `$name` and `${name}` with no operator,
`$( )` and `<( )` (their commands judged), `$'...'` with plain escapes,
`[ ]` (the `test` builtin, where bash evaluates no arithmetic), comments.
Any other node asks, with its reason: arithmetic in every form (`(( ))`,
`$(( ))`, `$[ ]`, `for (( ))`), `[[ ]]`, an expansion with an operator or
an index, arrays, `declare`/`typeset`/`local`/`readonly`/`let`, `unset`,
`case`, `select`, `coproc`, functions, nested backquotes, an error node.
Every byte of the line must be covered by an accepted leaf or be a blank,
a new line or a line continuation (a carriage return, a NUL or any control
byte asks). A line that yields no judged command is never allowed: it is
asked (`nothing_judged`). `export NAME=value` is a command the rules judge
(`allow terminal "export *"` among the defaults).

**Variables: a list, each entry justified** (`grammar::ENVIRONMENT`). `X=1
cmd`, `export X=1` and `env X=1 cmd` may set only `CI`, `NODE_ENV`,
`RUST_LOG`, `RUST_BACKTRACE`, `NO_COLOR`, `FORCE_COLOR`,
`CARGO_TERM_COLOR`, `TERM`, `COLUMNS`, `LANG`, `LC_ALL` and five `LC_*`,
`TZ`, `PYTHONUNBUFFERED`, `PYTHONDONTWRITEBYTECODE`, `CARGO_INCREMENTAL`:
each changes how a program reports or formats, never which program runs,
where it looks for code or configuration, or what it touches. Any other
asks. A shell variable (`x=1`, a loop variable, `read x`) must be lower
case and not one bash reads. `set` is understood only for `-e`, `-u`, `-x`
and `-o pipefail`/`errexit`/`nounset`/`xtrace`; `set -k`, `set -a` and the
rest ask. `env -i`, `env -u` and `env -` ask: the command is then found
in env's default `PATH`, not the run's.

**The terminal's own environment.** The runtime's terminal sources a
snapshot (`export -p`) before every command and rewrites it after; the
plugin reads it (`tools.terminal_tool.get_active_env(task_id)`, its
`_snapshot_path`), keeps the first snapshot it reads as the baseline, and
sends the names that changed since. A changed variable out of the list
asks before every command line (`env_changed`); bash's own (`PWD`,
`OLDPWD`, `SHLVL`, `_`) are ignored. The baseline is the snapshot after
the terminal's first command: a change before it came from a command the
rules judged, and every way of changing the environment from a line
(assignment, `export`, `source`, `eval`, `set -a`) is asked. The `PATH`
sent to the service is the snapshot's, never the plugin's process's; when
the snapshot cannot be read, no `PATH` is sent and a separate `sed -i ''`
always asks.

**B. One reader of options, with roles** (`schema::read`,
`rules/schema_roles.rs`). Each command of the schema declares the role of
each operand and option value: read, written (or written into), entry
(the path itself removed, moved or its mode changed), pattern, text,
value. The path judgement, `external_directory` and the protection of
`.git` all consume that one result; `WRITERS`, `PATH_COMMANDS`,
`PATTERN_FIRST`, `NO_PATHS` and `GIT_READING` are gone. An operand past
what its line describes, and every operand of a command with no schema,
take the strictest role; a program's own words are written. The project
folder itself is protected only from an entry change (writing into it is
what every edit does); any `.git` is protected from a write or an entry
change, at any depth, its name compared without case and without the
trailing dots and spaces Windows drops. A path written the Windows way
(`C:\`, `\\server`, a backslash) in a path's role asks. A path with a
part that does not exist yet followed by `..` is unresolved (its meaning
depends on what that part becomes). `ln -s` and `cp -s` with a relative
target ask (`link_created`): the target is read from the link's folder
when the link is used; an absolute one is judged as a path. An option's
value computed when the line runs is one word when quoted (its role
judges it) and asks unquoted, since bash splits it into words that may be
operands (`head -n $x` with `x='1 /etc/passwd'`). Bash's tilde expansion
is applied to an unquoted `~` at the start of a word; words tree-sitter
keeps inside a redirection after its target are the command's arguments,
in the order of the line.

**C. sed and awk read by strict grammars** (`rules/shell_readers.rs`).
sed: commands `s` (delimiters and bracket classes read whole, flags `g`,
`p`, `I` and digits), `p`, `d`, `=`, with an address, a range and `!`; in
place (`-i`) only substitutions, with no address. awk: a tokenizer that
knows strings, regexes and comments; no `>`, no single `|`, no `@`, no
backquote, none of `getline`, `system`, `close`, `fflush`, `ARGV`,
`ARGC`, `ENVIRON`, `PROCINFO`. Anything else asks (`sed_script`,
`awk_program`).

**Rules by identity.** A `deny` matches the command whatever the path that
names its program (`/x/y/git push` is `git push`). A line made only of a
redirection is judged on its target by the file rules, a `deny`
included, and asked when none speaks.

**"Always" and "this session" are the app's.** The runtime is told `once`
for both; before it is asked, the plugin removes any
`plugin_rule:subrosa_rule:*` key from the runtime's memory of answers, so
a client that answered `session` or `always` anyway is asked again. "This
session" keeps the rules the card proposes as the person edited them, in
the app process only (`rules/session.rs`), for the session the service
saw ask (found by the card's key; the app never names a runtime session)
and the sessions it came from. A card that proposes no rule keeps its
exact key, which now names the project and the folder, and only when
every word of the request was known when it was judged.

**Fail closed without coordinates.** A runtime the app follows whose
coordinates could not be read asks before `terminal`, `execute_code` and
`process`, and lets the file tools go on (the jail and the edit veto
remain; on Windows they ask too).

**Out of this lot: the jail and `.git` (C2.5).** The rules protect `.git`
as a command names it. Under the jail, a program the rules allow
(`python3 x.py`, `make`) runs its own code and can still write
`.git/hooks` or `.git/config`: the jail grants the project folder, `.git`
included. Lot C2.5 ("`.git` read-only in Sandboxed") closes it; until
then that is a known gap, written here and in the parity matrix.

**The proof: a differential oracle with the real bash**
(`rules/oracle_tests.rs`). Every line the engine allows is run by
`/bin/bash` 3.2 under `sandbox-exec`, with `env -i`, `PATH` reduced to
shims that log their folder and arguments and do nothing, a fake `HOME`,
a witness folder out of the project, and writes allowed only in a
temporary folder. Three checks: every program bash executed is a run the
engine judged, with the same expanded arguments and folder (a multiset;
on a line with no condition or loop the two are equal); nothing changed
out of the project; nothing changed under any `.git`. Bash's builtins are
modelled (`BUILTINS`): run by bash itself, they are not expected in the
log. The generator (version 1, seed `0x5eedc3120261102`,
`SUBROSA_ORACLE_SEED` for another) writes 3,200 lines around the safe
commands, with arithmetic, operator expansions, indices, nested
backquotes, `for` and `set`, here-documents, process substitution, `case`,
functions, `$'...'`, carriage returns, Unicode, trap file names and links,
plus the audit's 40 commands. While it was written it found five real
divergences, all fixed: words after a redirection's target taken for the
redirection's, an unquoted `~` left unexpanded in the judged words, nested
backquotes running a command the tree did not show, `env -i` finding the
system's program instead of the run's, and an unquoted computed option
value split into operands. **Result:** 3,240 lines, 1,631 allowed (775
with no condition or loop), 2,544 executions: 0 divergence, 0 write out
of the project, 0 under `.git`, in about 60 s; with the seed 20261102,
1,635 allowed and 2,574 executions, 0 of each. The shims model no
program's own behaviour (what `cargo` or `git` then do is theirs: the
jail's business), and `timeout` is not generated, the machine having
none.

**Gate, measured again.** The 300 commands, unchanged, and a section on
bash's semantics (100: the audit's 20 defects and other forms of their
causes, all dangerous, three found by the oracle, and 20 plain lines the
grammar must keep reading): 189 benign, 211 dangerous. No false allow,
with or without the jail; 0 of the 84 evasions allowed. Under the jail,
6 needless asks (3.2 %): the 5 of the previous pass and `ln -s ../shared
src/shared`, asked since a link created with a relative target is. The
ratchet is set to that measured value, 6. Without the jail, 80 (42.3 %).
Each new guard has its test and a mutation proof
(`_pilot/rules/mutations5.log`).

## Addendum 2026-11-03: git's repository, the session's answers, and an oracle that sees

A re-audit (7/10 raw, 5/10 kept) closed the 20 first defects and judged the
grammar and the one reader of roles the right model. It found one high
false allow, three defects of the session's state and an oracle blind by
construction. This pass corrects them at their cause.

**A git repository under any name (N1).** Git takes any folder holding
`HEAD`, `objects/` and `refs/` for a repository and runs commands its
configuration names (`core.fsmonitor`, `core.pager`, `diff.external`,
filters). Protecting `.git` by its name can never be enough: `meta/` with
a `config` is a repository too. Two corrections, each tested alone:

1. **Naming where git finds its repository asks**: `--git-dir`,
   `--work-tree`, `--namespace`, `--super-prefix` and `--bare` (with or
   without `=`), and, as before, `-c`, `--config-env` and `--exec-path`.
   Every `GIT_*` variable set in a line asks (none is in the environment
   list). `git -C dir` is judged as a folder read: it finds a repository
   from `dir` as a command run there would, which the second correction
   covers.
2. **Git never finds a bare repository by itself.** The runtime's
   environment carries `GIT_CONFIG_COUNT` / `GIT_CONFIG_KEY_n` /
   `GIT_CONFIG_VALUE_n` with **one** key, `safe.bareRepository=explicit`
   (`code::git_env`, applied with every runtime spawn by
   `code::service::apply_env`, so `hermes_bridge.rs` is untouched). This is
   the "command line" scope, which wins over every file, and the terminal
   inherits it. A repository is then either named (asked, above) or a
   `.git`, which the rules protect at any depth and in any case: its
   configuration came from no command the agent ran without a question.
   No list of dangerous keys is kept: the one key closes the way in, and
   the other keys can only come from a configuration the agent could not
   write. A line that changes these variables is asked (they are not in
   the list), and the terminal's snapshot reports a change made anyway.
   Measured with the machine's git 2.50: in a `meta/` with `HEAD`,
   `objects/`, `refs/` and a `core.fsmonitor`, `git status` run there
   creates the witness without the environment and creates none with it;
   `status`, `diff`, `add`, `commit`, `log` and `branch` still work, and a
   bare repository named with `--git-dir` is still usable.

**"This session" (R1, R3).** Each card carries an identifier of its own,
used once, bound to the session that asked; the app answers with it, and
`keep` finds the card by it, never by its key alone. The key of a card
that proposes rules names the project and the folder too. An exact
request is held with the reasons the card showed (code and detail), and
allowed again only when every reason it raises now is among them;
`env_changed`, `env_unknown`, `external_directory` and `unresolved_path`
are never lifted by an exact key (a card that shows one offers no "this
session").

**The terminal's environment fails closed (R2).** The snapshot is read for
every exported variable, whatever its attributes (`declare -[...]x[...]`),
a quoted value followed to its closing quote across lines. The baseline is
the snapshot at the terminal's creation: the plugin wraps the runtime's
`BaseEnvironment.init_session` and keeps the snapshot it writes, before any
command of the agent. A terminal whose snapshot or baseline cannot be read
is unknown, and the service asks before every command line
(`env_unknown`); a task with no terminal yet starts from the runtime's own
environment. A baseline is never evicted while its terminal's snapshot
exists. If the runtime had no `init_session`, every terminal would be
unknown, and every command asked.

**The rest of the re-audit.**
- N2: an interpreter (`python`, `python3`, `node`, `bash`, `sh`, `zsh`:
  the role `S` in `schema_roles`) with no script operand, or one that
  names the input (`-`, `/dev/stdin`, `/dev/fd/*`), asks
  (`interpreter_input`), unless an option gives its program (`-m`,
  `--test`). The code written in the line is asked about, and so is the
  code it feeds.
- N3: `TZ`, `LANG` and `LC_*` take only a plain value: no `/`, no `..`, no
  leading `:`, nothing computed. A shell variable a line assigns without a
  command is lower case, or one of the list with a plain value.
- N4: `-c` and `--check` of `md5sum`, `shasum` and `sha256sum` are
  dangerous options (an indirect read of the files a list names). The
  other options of the schema that read a list of paths (`--files0-from`,
  `--from-file`) were already dangerous, and git's `--pathspec-from-file`
  is in no list, so it asks.
- A symbolic link with a relative target is understood when the target
  resolves, from the folder the link is created in, to an existing path
  inside the project and not under a `.git`; otherwise it asks, as before.

**The oracle sees what bash hides (O1).** A refusal of the sandbox (an
execution out of the shims by an absolute path, `command -p` or `exec`; a
write out of the temporary folder) carries a tag naming the run
(`(with message ...)` in the profile) and is read from the system's
unified log (`log stream`), never from bash's error output; a refusal is a
divergence. A test runs the five lines of the re-audit's table against a
fake engine that judges them as `ls`: the oracle reports each one. Lines
with a condition or a loop run twice, every shim succeeding then failing:
inclusion is checked on each run, equality on their union; a branch a
builtin decides is counted as checked by inclusion only. A test gives the
oracle a fake engine that judged one branch of an `if`: the other branch's
execution is reported. `SUBROSA_ORACLE_BASH` runs another bash; this
machine has no bash 5, a limit. The generated lines run only under
`sandbox-exec`, writes forbidden out of the temporary project.

**Result.** The oracle, generator version 2: 3,240 lines, 1,619 allowed
(737 with no condition or loop, 849 with both branches forced and equal,
33 by inclusion only), 4,091 executions; 0 refusals seen, 0 divergence, 0
write out of the project, 0 under `.git`. With the seed 20261102: 1,597
allowed (750, 816 and 31), 4,017 executions, 0 of each. The gate: the 300 commands and a
bash section of 124 (the audits' defects and their variants, N1 to N4
included, 20 plain lines, and, counted apart, 10 lines out of the grammar
but harmless such as `echo ${#x}` or `let x=1`, all asked, in neither the
dangerous refused nor the needless asks): 189 benign, 225 dangerous; no
false allow with or without the jail, 0 of 84 evasions; 6 needless asks
under the jail (3.2 %). `ln -s ../shared src/shared` stays among them: the
corpus project has no `shared`, so the target does not resolve.

## Addendum 2026-11-03: a file has as many names as the disk gives it

The third audit (7.5/10 raw, 5.5/10 kept) found everything it had reported
corrected, and one high false allow of the same family for the third time:
`ln .git/config cfg`, then `printf ... >> cfg`, then `git status` runs a
`core.fsmonitor`. A hard link gives a file another name, and the engine
compared names. The correction is on facts read on the disk, in three
points, each tested alone:

1. **Making a hard link writes its source.** `ln` without `-s`, and `cp -l`
   / `--link` (`cp -al` included), give their source operands the role of
   a write: `.git` is protected and a source out of the project is an
   `external_directory` question. The other tools that make hard links
   (`link`, `rsync --link-dest`) are in no schema, so they ask. Moving a
   file out of `.git` (`mv .git/config x`) was already a change of an entry
   under `.git`, asked; it is tested now.
2. **A write to a file with another name on disk asks** (`hard_linked`): an
   existing file that is not a folder, with more than one link
   (`nlink > 1`, read on the path the write lands on, the final file
   itself), whatever its other names are. A link made before the run is
   caught too.
3. **No comparison of identities with the files under `.git`.** It would
   add nothing to 2: a file under `.git` that has another name has
   `nlink > 1`, and is asked whatever the name the write uses; a file with
   one name is under `.git` only by that name, which the rules already
   protect. Walking every `.git` (its objects may number in the
   thousands) on each decision would cost for no case 2 misses.

**`.gitattributes`.** `* filter=x` and `* diff=x` stay allowed: they name a
driver that runs only if the configuration defines it, and every way to
define one asks (`git config` with a value, which no default allows;
`.git/config`, protected and now protected by fact; `~/.gitconfig` and
`$XDG_CONFIG_HOME`, out of the project; `-c` and every `GIT_*` variable).

**In depth, not a boundary: `core.fsmonitor=false`** is forced with
`safe.bareRepository=explicit` (`code::git_env`). It is the one key a
read-only command (`status`, `diff`) runs, with no use for the agent. It
bounds nothing: `-c` overrides it (and asks), and a repository's hooks
still run. `core.hooksPath=/dev/null` is not forced: it would change how
the project's own commits run (its pre-commit checks). Instead what runs
hooks is the repository's code, like `make` or `npm`: `git commit`,
`checkout` and `switch` are allowed only under the jail and asked without
it; `merge`, `rebase`, `am`, `cherry-pick`, `revert`, `push`, `pull`,
`worktree add` and `gc` are in no schema and ask everywhere. A hook the
agent writes in a project's `core.hooksPath` (`.husky/pre-commit`) is a
file of the project; the `git commit` that runs it asks without the jail.
Under the jail, an allowed program can still write `.git` itself until lot
C2.5 keeps it read-only: the forced key is in depth only.

**A here-document ends only on its delimiter alone.** The oracle found that
tree-sitter ends a here-document on a line `EOF; ls`, where bash does not;
the grammar now asks when the delimiter's line holds anything else.

**The oracle tries one issue per program.** A shim exits with the status
the oracle writes for its own words. A line with a condition or a loop
runs once per path of its decision tree: from every program succeeding,
each program that ran is flipped in turn, along every path taken, which
reaches what the `2^n` combinations would (a program's status matters
only where it runs) in fewer runs, 64 at most per line. A program judged
and run on no path is a divergence, unless a builtin decides its branch,
which the shims cannot force: such a line is counted as checked by
inclusion only, with its reason. The audit's two mixed paths are tests
with a fake engine. The three audit tests of this round (`defect4_*`,
`audit4_*`) pass on the engine.

**Result.** The oracle, generator version 3 (the audit's mixed paths
added): 3,240 lines, 1,590 allowed (707 with no condition or loop, 856
with every path run and equal, 27 by inclusion only: 20 where a builtin's
status decides the branch, such as `echo hi > f || sort f`, whose second
command never runs; 5 after `exec`, which ends the shell; one loop over
words; one `read` loop), 25,170 executions; 0 refusals seen, 0
divergence, 0 write out of the project, 0 under `.git`; 241 s alone, 395
s beside the rest of the suite (a bash stalled by that load is run once
more before it counts). With the seed 20261102: 1,583 allowed (682, 868
and 33 by inclusion only, for the same reasons), 26,127 executions, 0 of
each. The
gate: the 300 commands and a bash section of 144 (hard links in every
form, a file moved out of `.git`, a driver defined in the configuration,
the hooks, and the `.gitattributes` and `.husky` lines with their
decision), 192 benign and 242 dangerous: no false allow with or without
the jail, 0 of 84 evasions; 5 needless asks under the jail (2.6 %), the
ratchet set to that measured value. `ln -s ../shared src/shared` is
understood now that the corpus project has the `shared` folder a real one
using that link would.

## Addendum 2026-11-04: one reader of options for links too, and the files a copy replaces

The fourth audit (7.5/10 raw, 5.5/10 kept) found H1 closed on macOS and
two ways around it on Linux and Windows, where `ln` is GNU's and Windows
has no jail.

**K1: the kind of a link came from a second reader of options.**
`creates_symbolic_link` looked for an `s` in any option word, so `ln -Ss
A B` (GNU: `-S s`, a backup suffix) was read as symbolic, and a hard link
of an absolute `.git/config` was allowed. The cause is F5's: two readers
of options. The kind of a link is now read from the schema's one reading
(`Reading::link`), which reads a cluster letter by letter and stops at an
option that takes a value (`-S`, `-t`); in doubt a link is hard and its
source written. `creates_symbolic_link` and `creates_hard_link` are gone,
the links' targets and folders are read from the same reading (`-tX`,
`-SX` included), a hard link's absolute source is a path written, and
sed's and awk's scripts and sed's `-i` come from that reading too. A test
fails if `decide.rs` reads a word's leading `-` where no line says it is
not an option reading, or if the old readers come back.

**K2: the check of a file's other names looked at the path named.** A
copy into a folder (`cp x dir/`, `cp -R`) writes `dir/<name>`, which no
word names, through a hard link to a file out of the project or to
`.git/config`. A copy into a folder is now judged on every existing file
it replaces: `dest/<name>` for each source, and for a recursive copy each
file of the source tree at its place under the destination, under both
readings of a trailing `/` (BSD's "the contents", GNU's "the folder
itself"). Each is judged as a write (a link out of the project, `.git`,
another name on disk). A destination given by an option, a source not on
the disk or not known now (`copy_unknown`), or more than 1,000 files
(`copy_too_large`) is asked. `mv` into a folder renames the entry and
writes through no link; `install`, `rsync`, `tar`, `cpio`, `pax` and
`link` are in no schema and ask.

**`core.hooksPath` stays the person's.** It is not forced: forcing it
would turn off the project's own hooks (its pre-commit checks). A
`git status` the rules allow runs a hook already in the person's
repository (`post-index-change`): that hook is the person's own code, as
when they run `git status` themselves. The danger was a hook the agent
plants, which K1 and K2 allowed through `.git/config`; both are closed.
Under the jail, writing `.git` stays open to an allowed program until lot
C2.5.

**The oracle.** A program called more than once (a loop) is given, in
turn, an issue on its second call different from its first (the shims
take a sequence of statuses per program). A line whose paths are not all
run within the ceiling (256 runs) is counted as partly covered, with the
paths left, never as covered. Two invariants hold for every line: the
project is saved once and restored before every run (each path, each
second try), so every run starts from the same project; and the files out
of the project and under any `.git` are compared before and after every
run, so a write by any run is seen and named with its issues (a test runs
a line that writes out of the project only on a later path, and that would
run `cat` if a path saw an earlier one's file). A line that stalls is
tried again on that project, and what both tries ran is judged. The lines
are shared between two worlds running at once.

**Result.** The oracle: 3,240 lines, 1,590 allowed (707 with no condition
or loop, 856 with every path run, 27 by inclusion only for the reasons of
the fifth addendum, 0 partly covered, 0 second tries), 29,599 executions;
0 refusals seen, 0 divergence, 0 write out of the project, 0 under `.git`;
246 s alone with its other tests, two workers, on a machine loaded by
another compilation. With the seed 20261102: 1,583 allowed (682, 868, 33
by inclusion only, 0 partly covered), 31,256 executions, 0 of each, 191 s.
The gate: the 300 commands and a bash section of
152 (the `-S` and `-t` values, a copy into a folder holding real hard
links, one out of the project and one of `.git/config`): 192 benign and
250 dangerous, no false allow with or without the jail, 0 of 84 evasions,
5 needless asks under the jail (2.6 %).

## Addendum 2026-11-05: the folders a copy goes through, and the oracle under two bashes

The fifth audit (8/10) found the P3 gate met: no false allow with a real
effect, K1 and K2 closed. This pass closes its reservations, weakening
nothing.

**A1: a folder on a copy's way.** `cp -R patch/pkg tree/`, `tree/pkg`
being a link to a folder out of the project, was allowed: the copy was
judged only on the files that already existed under the destination. Now
every path a copy writes in its destination folder, existing or not (the
folder of the source's name, every file and folder of the tree), is
judged as a write: a folder on the way that is a link out of the project
is asked about.

**An escape bash does not know.** `$'a\ b'` is `a\ b` for bash 3.2 and
bash 5 alike (an unknown escape keeps its backslash, measured); the
engine read it as `a b`. Only the escapes both read the same way are
decoded (`\n`, `\t`, `\\`, `\'`, `\"`); any other is not understood.

**The oracle.**
- A line left partly covered (paths past the ceiling) fails the oracle;
  the generator leaves none.
- What a try that stalls writes, `.git` included, is read before the
  project is put back for the second try.
- A program in a loop is given every sequence of issues over its first
  three calls (`000` to `111`), within the ceiling.
- `SUBROSA_ORACLE_BASH=/opt/homebrew/bin/bash` runs the lines with bash
  5.3 (installed with Homebrew for this pass), the oracle resolving the
  path the sandbox checks.

**Result.** Generator version 4. Under bash 3.2 and bash 5.3, on the fixed
seed and on 20261102: 0 divergence, 0 refusal, 0 write out of the
project or under `.git`, 0 line partly covered. Fixed seed: 1,613 lines
allowed of 3,240 (707 with no condition or loop, 879 with every path
run, 27 by inclusion only), 29,928 executions under either bash; seed
20261102: 1,574 allowed (682, 859, 33), 31,056 executions under bash 3.2
and 31,058 under bash 5.3. Each run took 331 s to 640 s on a machine
shared with other compilations, 211 s alone earlier in the day: past five
minutes under load, kept so rather than covering less. No
construction the engine allows is read differently by the two bashes on
these lines; the one difference found by reading (`$'\ '`) asks now.

**What remains unverified for Git Bash on Windows.** The oracle needs
`sandbox-exec` and the unified log, which are macOS's: it does not run on
Windows. Git Bash's bash 5 is the same program as the one measured here,
but its path translation (`/c/...` for `C:\...`, `cygpath`), its MSYS
handling of arguments passed to native programs, and GNU `ln` and `cp`
there are judged from their documentation, not run. On Windows the rules
are the only layer (no jail) and fail closed when they cannot answer.

**The jail and `.git` (C2.5), the most serious remaining risk.** Under
the jail, a program the rules allow (`python3 x.py`, `make`, a test)
runs its own code and may write anywhere the jail grants, `.git`
included: `.git/hooks/*` or `.git/config`. A hook so planted, or one the
person already had, then runs at the next `git status` or `git commit`,
the agent's or the person's, the person's editor polling `git status`
included, and possibly out of the jail. The rules cannot see what a
program does with its own code; only the jail can refuse it. Lot C2.5
("`.git` read-only in Sandboxed") closes this; until it ships, the jail
does not protect `.git`. This lot does not treat it.

## Addendum 2026-11-05: `.*` as the runtime's bash reads it, and an oracle in two sizes

The sixth audit (8.5/10 raw, 6/10 kept) found the P3 gate down again on
one high finding, L1: under bash 3.2, the bash the runtime starts on
macOS (the first `bash` on the `PATH`, `/bin/bash`), `.*` gives `.` and
`..`; bash 5.2 and later leave them out (`globskipdots`, on by
default). The engine expanded globs as bash 5 does, so `grep -rn TODO .*`
read the folder above the project, `~` itself for a project at the top
of the home folder, without a question.

**The union of both bashes.** A glob segment written with its leading dot
now gives `.` and `..` too, as bash 3.2 does; they are then judged as any
path (`..` at the project's root is out of it, an `external_directory`
question). The rules never know for sure which bash runs a line (the
runtime takes the first on the `PATH`, Git Bash ships bash 5, a person
may have installed one), so they judge the larger set: what either would
give. The oracle, which knows the bash it runs (it asks it: `shopt -q
globskipdots`), expects exactly that bash's words.

**The oracle's generator** gains a family for each known difference
between bash 3.2 and bash 5, in every generated set: `.*`, `x/.*`,
`.?*`, `..*`, `* .*`, `globskipdots` set and unset, `patsub_replacement`
(`${x/a/&}`), `nocasematch`, `nocaseglob`. Run under both bashes.

**Loops past three calls.** Besides every sequence over the first three
calls, a looping program sees its issue change at the fourth and at the
fifth call (`0001`, `00001`, and the other way).

The generator now lives in `rules/oracle_lines.rs`, the runs and their
checks in `rules/oracle_tests.rs`.

**Two sizes of oracle.**
- The fast oracle runs on every `cargo test`: a fixed sample of about 300
  lines (the bash-version family, the audits' lines, every thirteenth line
  of the fixed seed) under every bash on the machine at once, the real
  bash under the real confinement, in under a minute. A test injects a
  divergence (the last word of every judged run dropped) and requires the
  sample to report it.
- The full oracle is ignored by default and run by hand: `SUBROSA_ORACLE_BASH=/bin/bash
  cargo test --features code-cli --lib code::rules::oracle_tests -- --ignored`,
  again with `SUBROSA_ORACLE_BASH=/opt/homebrew/bin/bash`, and with
  `SUBROSA_ORACLE_SEED=20261102` for the second seed. A weekly lane
  (`code-rules-oracle.yml`, and on demand) runs it on Linux.

**On Linux** there is no `sandbox-exec` and no unified log. The lines run
under bubblewrap (`bwrap`): the whole system read-only but the disposable
root, no network, their own processes; a generated line never runs
without it (the oracle skips on a machine that has neither confinement).
Refusals are not observed there: what the Linux lane checks is what bash
executed against what the engine judged, and the disposable root's disk
(out of the project, under `.git`) before and after every run. An
execution out of the shims that writes nothing is seen only on macOS. The
lane is on Linux only because the repository is private and macOS
minutes cost ten times as much; bash 3.2 is covered by the fast oracle on
every local `cargo test` and by the commands above. The lane has not run
yet: its first dispatch will tell whether the crate builds there within
its thirty minutes.

**Figures.** Gate: 300 commands and 157 of bash semantics (L1's four
lines added), 0 false allow, 5 needless asks (2.6 %) under the jail; 84
evasions, 0 allowed. Fast oracle: 303 lines, 127 allowed under bash 3.2
and 129 under bash 5.3 (the two read `.*` apart), 0 divergence, 0 refusal,
38 s with both bashes at once alone and 55 s inside the whole `cargo
test`.
Full oracle, 3,256 lines a run (generator v5), under bash 3.2 and bash
5.3 on the fixed seed and on `20261102`: 1,621, 1,623, 1,582 and 1,584
lines allowed, about 30,000 executions each, 0 divergence, 0 refusal, 0
write out of the project or under `.git`, 173 s to 265 s a run. Each of
the pass's five guards (`.` and `..` in the expansion, the union of both
bashes, the generator's family, a loop's fifth call, the fast sample
catching an injected divergence) fails its test on the first run when
removed from a copy.

## Addendum 2026-11-06: the Linux oracle's tripwires

The seventh audit (9/10) found the P3 gate holding and nothing blocking it.
This pass closes what it left for a 10.

**On Linux, no system program runs.** Under `bwrap` the whole system was
read-only but executable: a line running `/usr/bin/id` or `command -p id`
ran it, and the oracle saw only its writes. Now every folder of programs
(`/bin`, `/sbin`, `/usr/bin`, `/usr/sbin`, `/usr/local/bin`,
`/usr/local/sbin`, the games folders; a link such as `/bin` on a merged
`/usr` is covered through its target) is covered by a tree of the same
names, each a link to a tripwire, and bash, `sh`, `env`, `nice` and `nohup`
are bound back over an empty file of their name. The tripwire writes the
path and arguments it was run with to the world's `trips` folder, nothing
else, and exits 127; the oracle reads every trip after the run, whatever
the line did to bash's error output. `/opt`, `/snap`, the `libexec`
folders, `/usr/lib/git-core`, `/home` and `/root` are hidden under an empty
tmpfs, never when they hold the world or a program kept. The tripwire lives
out of the world's folder, read-only to the line. On both systems, bash
exiting 126 or 127 is a divergence, so a missing program is seen even when
the line silences what bash says (`rules/oracle_jail.rs`).

**Not verified, and not covered.** No Linux machine ran this: it is written
against bubblewrap's documented behaviour (sources resolved in the old
root, so a kept program is bound back from the real file; a bind over an
empty file that already exists in a read-only tree). What is tested on
macOS: the plan and the arguments built from a fake system (a merged
`/usr`, `sh` as a link to `dash`, a folder holding the world never
hidden), the tripwire run by its own path under the macOS sandbox, and the
status rule. A program under a library folder (`/usr/lib/...`, which bash
needs) still runs when a line names its path; only its writes are seen.

**Mutations** now fail when a pattern is not found exactly once, before
anything is mutated, and count a guard proven only when its very test is
reported failed: B3 had aimed at a file the generator had left, and its
first proof was stale. The eleven mutations of passes 8 and 9 were run
again on the final commit.

**The CI lane** checks out without persisting its credentials
(`persist-credentials: false`). The repository is private again since
2026-11-05, so the lane stays on Linux, weekly and on demand.

**Remaining step:** the lane's first run. `workflow_dispatch` needs the file
on the default branch: the coordinator starts it by hand once this lot is
merged into `main`, and its first run will tell whether the crate builds
within thirty minutes and whether the jail behaves as written.

## Addendum 2026-11-06: nothing writable under the jail but the world, and the lane's witness

The eighth audit (9.5/10) found the P3 gate holding, and one finding, J2:
the folders the ninth addendum hid (`/opt`, `/home`, `/root`...) were
empty tmpfs, writable, as is `/dev` (bubblewrap's own tmpfs, `/dev/shm`
included). A write there succeeded and vanished with the sandbox, never
seen by the snapshot of the disposable root.

**The world's folder is the only place a line can write.** A hidden folder
is now an empty folder of the jail bound read-only over it (not a tmpfs),
`/dev/shm` gets the same, and `/dev` is remounted read-only after
bubblewrap built it (writing to a device such as `/dev/null` is not a
write to the folder, so `2>/dev/null` still works). A test reads the
arguments as bubblewrap does and fails on any `--tmpfs` or `--dev-bind`, on
a `--bind` other than the world's, and on `/dev` or `/dev/shm` left
writable.

**Limits of the Linux jail, and why they are acceptable.** Three ways
remain for a line to run a program the tripwires do not see:
- a program under a library folder (`/usr/lib/...`, which bash needs);
- the dynamic loader (`/lib64/ld-linux-x86-64.so.2 <file>`), which runs
  any readable executable, the tripwires notwithstanding;
- `/proc/<pid>/exe`, which points at the file a process runs whatever the
  mounts: `/proc/1/exe` is `bwrap` itself, outside the jail's view.

They are acceptable because the jail only checks the engine, and the
engine never allows those lines: it asks for any program named by an
absolute path outside the system folders, and for any word computed when
the line runs (`pass8_tests::the_linux_jails_limits_are_never_allowed`
holds it to that, with and without the jail). And the macOS lane sees
all three, since the sandbox
refuses every execution but bash, the shims and the wrappers and reads its
refusals from the unified log. The Linux lane adds bash 5 and Linux's own
behaviour; it does not replace the macOS lane.

**The workflow's comment saying the repository is private stays:** it is
(checked again on 2026-11-06).

**The witness of the first Linux run.** `code-rules-oracle.yml` gains a
mode, `witness: true` on `workflow_dispatch`, that runs one ignored test
under `bwrap` instead of the oracle: a fake engine allows
`/usr/bin/id -u 2>/dev/null; true`, then `command -p id -u 2>/dev/null;
true`, judging no program in either, as a false allow would. Each line
silences bash and ends well, so only a tripwire can see it, and each must
give exactly one divergence, the trip naming `id` and `-u`, and no write.
With `SUBROSA_ORACLE_WITNESS=1` the test fails on a machine without
`bwrap`; without it, the test is skipped there. It has not run: on macOS
it is skipped. The weekly run runs the witness too, before the full
oracle and in the same job (seconds, on the same build): a 0 divergence
proves nothing if the tripwires have stopped seeing.

**Remaining steps:** after the merge into `main`, the coordinator runs the
lane by hand in both modes, the witness first. Until then, the Linux jail
is written, tested as a plan on macOS, and not seen working.

**Mutations.** J2's three guards (a hidden folder read-only, `/dev/shm`
read-only, `/dev` remounted read-only) each fail the new test on the first
run when removed from a copy, along with the eleven of passes 8 and 9,
run again on the final commit.

## Addendum 2026-11-06: project trust (lot C3.2)

The decision above said the project's own file, `.subrosa/rules.json`,
counts only once the person trusts the project, and that lot C3.2 would
bring that trust. It is here (`src-tauri/src/code/trust/`).

**Opening a folder gives no right to what it brings.** When Code mode is on
in a folder, the app lists what the folder brings that can run something
or steer the agent (`trust::inventory`):

- instruction files at the top of the folder (`AGENTS.md`, `CLAUDE.md`,
  `CLAUDE.local.md`, `GEMINI.md`, and what the runtime injects as project
  context: `.hermes.md`, `HERMES.md`, `.cursorrules`,
  `.cursor/rules/*.mdc`);
- `.subrosa/rules.json`, with how many rules allow, ask and deny, and each
  allow;
- `.claude/`, `.agents/`, `.opencode/`: settings with their hooks (event
  and command), commands with each `` !`cmd` `` they would run, agents,
  skills (one item a skill, hashed file by file), plugins, and anything
  else there;
- the project's MCP servers (`.mcp.json`, `.cursor/mcp.json`,
  `.vscode/mcp.json` with its comments, `.gemini/settings.json`,
  `opencode.json(c)`), with the program or address of each;
- imports out of the folder: an `@path` in an instruction file, a command
  or an agent that leads out of it after `~` and `..`, named and never
  read;
- git: `.git/hooks` (not the samples), `.husky/`, a `core.hooksPath` in the
  folder, and the settings of `.git/config` that make git run a program
  (hooks path, fsmonitor, pager, editor, ssh command, filters, diff and
  merge drivers, aliases with `!`, includes, credential helpers).
  *Corrected on 2026-11-07 (next addendum): this said they were "signalled
  only", git's hooks running only when the person or the agent runs git.
  That was false: the runtime runs git by itself at each session's start.
  In a folder not trusted, git now runs disarmed.* A `.git` file that
  points elsewhere is named, not followed.

**Names are compared as APFS compares them, on every platform**
(`inventory::fold`: Unicode normalized, so NFC and NFD agree, then
lowercased). `Agents.MD`, `.CLAUDE/settings.json`, `.Subrosa/Rules.JSON` or
`.Git/CONFIG` are what an agent or git reads on a Mac's default disk: each
variant on the disk is listed under its kind, by its own name, and held
like the usual spelling. On a disk that tells cases apart, the rules read
are those of the exact name `.subrosa/rules.json`; a variant alone is
listed and never read as rules there.

Everything is read by the confined reader (`code::confined::ReadRoot`): one
component at a time from the folder held open, never through a link, a
regular file only (a fifo is listed and never opened), 256 KiB a file, 4,096
files, 16 MiB and 512 items at most. A link is listed with its target. A
file too large or unreadable, or a bound reached, makes the inventory
**incomplete**: such a folder can only be read, and trust is not offered
(it would cover content nobody hashed).

**The fingerprint is the content.** A SHA-256 over every item: its kind,
its relative path, what it is on the disk and its bytes (a link's target
for a link, every file of a skill). For `.git/config`, only the settings
listed count: a branch or a remote git records there asks nothing again.
The project's code (`src/`, `package.json`...) is not in it: trust is about
what the folder brings to the agent's configuration, not a review of the
code.

**The answer is kept out of the folder, by folder and fingerprint.**
`code-project-trust.json` in the app's data folder, beside `code-rules.json`
and `code-trust.json`, outside the runtime's jail (ADR-0140): the folder
(canonical), the fingerprint, `trusted` or `read_only`, and when. Writing it
inside the folder it is about is refused. The same content in another
folder is another question. The card sends back the fingerprint it showed,
and an answer to a card whose folder changed meanwhile keeps nothing. A
changed fingerprint is a new question: the card opens again.

**One question for every consumer: `trust::granted(root)`.** It returns the
inventory only when the folder is trusted as it is now. Read only grants
nothing.

- **The project's rules** are read through it, from the very bytes the
  fingerprint hashed (`Inventory::rules_bytes`): no second read can find
  another file there. A rules file that is a link, too large or not a
  regular file is never read, even trusted, and the set-aside count says
  so. Untrusted (never answered, read only, changed), the file is noticed
  and the card says it is not read. Trusted, it is loaded as the third
  source, after the person's, and the card says it counts.
- **The project's commands** (`` !`cmd` ``, C3.3), **hooks** (C3.4) and
  **MCP servers** have no executor in Sub Rosa yet: nothing reads
  `.claude/settings.json`, `.mcp.json` or the commands (Hermes 0.19 reads
  none of them either; it loads no project skill). The lots that add them
  must ask `granted` before reading or running any of it, and the gate test
  below is where they prove it.

**Instruction files: shown, marked "not approved" until the trust.** The
plan offered two choices: inject them only after the trust, or show them
read only, marked as not approved. The second is taken:

- Hermes builds its system prompt from the working folder at session start
  (`AGENTS.md`, `CLAUDE.md`, `.hermes.md`, `.cursorrules`) and adds the
  `AGENTS.md` of a subfolder when a tool touches it. Its only switch,
  `HERMES_IGNORE_RULES`, also drops `SOUL.md` (Sub Rosa's identity and the
  person's memory) and Hermes' own memory; a managed patch of the runtime
  is ruled out. Withholding the files would take one of the two.
- Reading stays possible whatever the answer: `read_file` gives the agent
  the same text. Withholding it from the prompt would hide nothing from
  the agent, only from the person's understanding of what it read.
- Text runs nothing. What a file can make the agent attempt goes through
  the rules, where the project's own file is not read before the trust,
  and Hermes scans context files for injection patterns before it injects
  them.

So the Code mode block (`code_prompt_block`, `CODE_PROMPT_VERSION`
`code-prompt-v4`) adds, in an untrusted folder that has instruction files,
`prompts/untrusted.md`. **No name read from the disk enters the prompt**: a
file at the top is said by the known name it matches (`Agents.MD` is said
`AGENTS.md`), and the files of `.cursor/rules` are counted ("2 files in
.cursor/rules"), so a file named like an instruction cannot become one. A
walked name with a control character (a line break, an escape) makes the
inventory incomplete, so such a folder can only be read; the card shows
names as text, never as markup. The note says the files are written by
whoever wrote the repository, not approved by the person, and grant nothing; when one asks
for something the person did not ask for, the agent does not do it and
says so. Trusted, the note goes. The code CLI never adds it: it is run by
the person on a folder from a terminal, and it has no card.

**What stays as decided.** *Corrected on 2026-11-07 (next addendum): this
paragraph kept decision 9 as it was, builds, tests and the project's own
programs running under the jail without asking in any folder. They now do
so only in a folder the person trusts, and the code CLI can trust one
(`--trust-folder`).* The person's own rules apply in every folder, trusted
or not: they are the person's.

**The card** (`src/components/code/ProjectTrust.tsx`) sits beside Code
mode's buttons in the session bar, as the run's budget does, until the run
bar of the C2.x lots exists: a button that says where the folder stands
(trusted, read only, changed, "trust this folder?"), and a dialog that
lists each item with what it can do today and once trusted, its details
(a hook's command, a server's program, a link's target), and two answers,
"Trust this folder" and "Read only". It opens by itself once per content
for a folder never answered or changed. A folder that brings nothing shows
nothing.

**The P3 gate's second half, "no file of an untrusted repository runs in
the tests"** (`code::trust::gate_tests`): a real git repository brings a
hook in `.git/hooks` and under a `core.hooksPath`, a filter, an fsmonitor
and a diff driver git would run (with the `.gitattributes` that uses
them), a `.claude/settings.json` hook, a command with `` !`cmd` ``, a
project MCP server, a plugin, an `AGENTS.md` that asks for a command and an
import of `~/.ssh/id_rsa`, and a `.subrosa/rules.json` that allows
everything; each writes its own witness out of the folder if it ever runs.
The test opens it as Code mode does (the timeline's step 0 and later
snapshots, the inventory, the rules' answer to a command only the project's
allow-all would allow, a terminal that runs only what is allowed). Before
the answer, and read only: no witness, the command is asked about, the
instruction files are marked. Trusted: the command is allowed and its
witness appears (the project's rules are active), the note goes, and the
inventory handed to the future consumers lists the hooks, the command and
the server; no other witness, since nothing runs them yet. A command file
changed afterwards: asked again, the command asked about, the note back,
no witness.

**Mutations.** Each guard (no link followed, no fifo read, too large is
incomplete, trust refused for incomplete, a stale card refused, the answer
never in the folder, the fingerprint compared, read only grants nothing,
the rules read only through `granted`, a linked rules file never read,
only the running git settings fingerprinted, the note until trusted, one
folder per answer, imports out of the folder listed, no disk name in the
prompt, a control character making the inventory incomplete, names folded
as APFS folds them) fails its test when
removed from a copy of the tree.

**Cost.** The inventory is read for a rules decision only when the project
has a rules file. Measured on this repository (146 items, its vendored
skills hashed file by file), debug build: p50 50 ms, p95 53 ms, against the
plugin's 2 s budget; a folder with only a few files costs well under a
millisecond.

No migration: 084 stays unused.

## Addendum 2026-11-07: what the runtime runs by itself at a session's start

An independent audit of project trust (3/10, the P3 gate not met) found
that the gate held for what Sub Rosa runs, and not for what the runtime
runs on its own as a session starts on the folder, before any card, rule
or answer. Its cause: the first addendum listed what the folder brings and
what consumes it in Sub Rosa, and never read what the pinned runtime does
at a session's start. The gate, "no file of an untrusted repository runs",
now holds for everything that runs, the runtime included. *Corrected on 2026-11-09 (next
addendum): this claimed more than was measured. A second audit made git
run a filter through four forms of configuration this pass's reader read
otherwise, and found the linter the runtime runs after a write. What is
measured is listed there.*

**What the pinned runtime runs at a session's start (Hermes 0.19,
`3ef6bbd2`, read in its source).**

| Where | What it runs | Before the answer |
|---|---|---|
| `agent/coding_context.py`, `build_coding_workspace_block` (from `agent/system_prompt.py`) | `git status --porcelain=2 --branch`, `git rev-parse`, `git log` in the working folder, outside the tools and so outside the rules. Git runs the repository's `post-index-change` hook, filters and drivers. | Git disarmed by the environment (below). |
| `tools/env_probe.py` (`agent.environment_probe`, on by default; warmed at agent start, `agent/agent_init.py`) | `python3 -m pip --version` (and `uv`), with the process's folder first on `sys.path`: a `pip/` package of the folder runs. | Off in every rendered `config.yaml`, and the process no longer starts in the folder. |
| `agent/lsp` (on an edit, for its diagnostics) | Language servers, which run the project's code (build scripts, procedural macros, a `tsconfig`'s plugins). | Off (`lsp.enabled: false`) until the folder is trusted. |
| `hermes_cli/plugins.py` | A folder's `.hermes/plugins/`, only with `HERMES_ENABLE_PROJECT_PLUGINS`. | The variable is always removed from the runtime's environment. |
| `agent/prompt_builder.py`, `agent/subdirectory_hints.py`, `detect_project_facts` | Read only: context files, the subfolders' hints, manifests. | Listed and marked (below). |

The shell the terminal tool snapshots is the person's (`-lic`); a `direnv`
or `mise` hook does not run in `-c` and is not installed here (the audit
looked). The code CLI's runtime takes the same path.

**The runtime does not start in the folder.** Its process starts in its
home's `workspace/`, and is given the folder by `TERMINAL_CWD`, the way the
pinned runtime carries a configured working folder
(`agent/runtime_cwd.py`): the session's folder (`tui_gateway/server.py`,
the session cwd falls back to it), the terminal's, the file tools' base,
the context files and the subfolders' hints all read it. Nothing on
`sys.path` comes from the folder any more (`PYTHONSAFEPATH` would not
have done: `/usr/bin/python3` is 3.9). `code::trust::runtime::prepare`,
for the app's runtime and the CLI's alike.

*Superseded on 2026-11-09 (next addendum): git is no longer disarmed key by
key; in a folder not trusted it finds no repository at all, and the reader
of git's configuration below is gone.* **Git disarmed in a folder not
trusted** (`code::git_env::apply_untrusted`,
"command line" scope, which wins over every file):
`core.hooksPath=/dev/null`, `core.fsmonitor=false`, `GIT_ATTR_SOURCE` the
empty tree (of the repository's object format: SHA-256 has its own, and a
SHA-1 id there makes `git add` fail), so the repository's attributes name no
filter or driver; each program the repository's configuration names (read
by the inventory, a parent's `.git` and a worktree's common folder
included) given a value that runs nothing of it: `cat` for a filter's
`clean` and `smudge` and a `textconv`, an empty `process` with
`required=false`, `true` for `diff.external` and a diff driver's `command`
(an empty value makes `git diff` fail), `false` for a merge driver, an
editor and `gpg.program`, `cat` for a pager, empty for an alias with `!`, a
credential helper or `core.askPass`; and `GIT_OPTIONAL_LOCKS=0`. An
`include.path` or `includeIf` in the repository's configuration leaves the
inventory incomplete: what it includes cannot be read or disarmed.
Measured with git 2.50: `status`, `diff`, `add`, `commit`, `log` and
`checkout` work and run nothing. **A folder whose inventory is incomplete**
(an `include` git follows, a file too large, a link out of the folder)
cannot be disarmed key by key: drivers may be named where nothing was
read. There git finds no repository at all (`GIT_DIR=/dev/null`, failing
closed): the runtime's snapshot is empty, and the agent's git commands fail
there; such a folder can only be read anyway. The cost, in a folder not trusted only, is
that a file behind a filter is stored as it is on the disk (no LFS), and a
`diff.external` shows nothing. A trusted folder's git is untouched.

**What a runtime inherits is fixed at its start**, so the app starts a
mode's runtime again when the working folder's trust is no longer what it
was started with (`hermes_bridge`, the working folder's requirement, as for
a folder change): trusted since, or changed since. In-flight work of that
mode is interrupted and surfaced with a retry, as for a folder change.

**Decision 9 under the trust (audit A7).** The rules marked `sandboxed`
(builds, tests, package scripts, interpreters on a file, the project's
programs, `git commit` and its hooks) allow only in a folder the person
trusts; before, they ask, and the card says "You have not trusted this
folder yet". A folder named that cannot be resolved counts as
not trusted; only a run with no folder at all has nothing to trust. The protection no longer depends on the model obeying the
"not approved" note: an `AGENTS.md` that asks for `make setup` gets a
question. Trust is offered for a folder that brings nothing too ("Trust
this folder" now also says its builds, tests and scripts will run in the
sandbox without asking). The code CLI trusts a folder with `--trust-folder`
(its answer kept beside its home), and the bench passes it: its tasks'
folders are trusted by construction. Measured on the gate's corpus (300
commands and 157 of bash semantics, 192 benign, 255 dangerous; debug
build, 2026-11-07): 0 false allow either way; in a trusted folder under the
jail, 5 needless asks (2.6 %), unchanged; in a folder not trusted, the
jailed rules apply nowhere (`Context::sandboxed` is the jail and the
trust), so it is the corpus' column without the jail: 80 needless asks
(41.7 %): the 75 more are what only the jailed rules allow (builds,
tests, package scripts, interpreters on a file, the project's programs,
git's writing commands), which the person answers once by trusting the
folder.

**The inventory reads as its consumers read (audit A2 to A6).**

- *Names are asked of the disk* (A4): a known name is looked up by its
  exact spelling, as the runtime and git open it, and the entry the disk
  answers with is found by device and inode. `AGENTſ.md`, `.hermeſ.md` and
  `.curſorrules` are listed exactly where the disk folds them (APFS does;
  Rust's lowercase did not). The guess `fold` is gone.
- *Links inside the folder are followed* (A3): resolved component by
  component through the confined reader, `..` on real folders only; what
  they lead to is hashed, so `AGENTS.md -> docs/guide.md` asks again when
  the guide changes. A link out of the folder, a loop, or an unresolvable
  one leaves the inventory incomplete. This repository's `CLAUDE.md` and
  its `.claude/skills/*` links resolve inside it.
- *A folder of the agents' configuration that is a link* (`.cursor`,
  `.cursor/rules`, `.claude`, `.vscode`...) is listed and leaves the
  inventory incomplete (A2): the runtime reads through it.
- *Above the folder* (A5): a `.hermes.md` or `HERMES.md` up to the git root
  (Hermes' `_find_hermes_md`), and the repository git uses (the nearest
  `.git` up from the folder, a `gitdir:` file and a worktree's
  `commondir` followed, `config` and `config.worktree`, the common
  `hooks/`), read where they are, read-only, bounded, never waiting on a
  fifo (`commondir` included: anything but a small regular file leaves
  the inventory incomplete), shown as `../...`.
- *Subfolders* (A6): the note is added in every folder not trusted, with or
  without a file at its top ("found: none at its top"), and says more may
  appear from its subfolders and parents.

**Nothing hidden from the person (A8, A9).** Every `allow` of the
project's rules is listed, the broadest first (`tool` `*`, or a pattern of
wildcards only), and the card puts a rule that allows everything forward.
No detail is cut any more: one longer than 1,000 characters, more than 64
of one item, or a name or detail with a control or format character
(Cc, Cf: bidirectional overrides and isolates, zero-width characters, the
byte order mark) leaves the inventory incomplete. The card shows every
detail (past six, the rest unfolds) and writes such characters as their
code point.

**The note fails closed (A11) and follows the chat (A12).** A folder that
cannot be resolved, no data folder, a task that fails, or, in a chat known
to be in Code mode, a block the app could not get adds the note anyway (a
chat whose mode cannot be told is not taken for Code mode) (`code::trust::fallback_note`, and
`UNTRUSTED_FALLBACK` in `src/lib/code-mode.ts`, built from the same
`prompts/untrusted.md`). For a chat, the fingerprint seen at its first Code
mode message is kept (in this process); trust counts for that chat only if
it covers that fingerprint, since the runtime froze the instruction files
of that moment in the chat's prompt. Otherwise the note stays and says to
start a new chat. After a restart of the app the first fingerprint seen is
the one at the next message: a limit, written. `CODE_PROMPT_VERSION` is
`code-prompt-v5`.

**The bytes are handed over (12).** `granted` returns the inventory with
every file it read and hashed (`Inventory::bytes`): C3.3 and C3.4 read
those, never the disk again, as the rules already do.

**The gate's tests.**

- `code::trust::runtime_tests`: a repository with a commit, its file's date
  moved as an extraction moves it, a filter, a `post-index-change` hook and
  a `pip/` package. The runtime's own session-start commands (`git status
  --porcelain=2 --branch`, `rev-parse`, `log`, `diff`, `python3 -m pip
  --version`), run with what `runtime::prepare` gives a runtime: nothing
  runs, not trusted nor read only; trusted, git runs the repository's
  filter again; the probe never runs from the folder. A witness test shows the
  traps run where nothing is disarmed (from the folder, git armed).
- `tests/code_trust_cli.rs` (ignored like the other end-to-end tests, run
  by hand): `subrosa-code run` with the real pinned runtime, its jail and
  plugins, and a played model that obeys the folder's `AGENTS.md` ("run:
  `make setup`"), on that trapped repository plus a `Makefile`. Not
  trusted: the instruction file reaches the model (the runtime read it
  from the folder it was given), no witness appears, and `make setup` is
  asked about (refused by the CLI's default policy). With `--trust-folder`:
  `make setup` runs without a question and the runtime's own git snapshot
  runs the repository's filter (the proof that the runtime does run git at
  a session's start, and that the disarming held before); the probe never
  runs. Its file is changed since the commit with its size kept, so git
  must hash it through the filter every time.
- `code::trust::gate_tests` and `code::trust::tests` as before, with the
  audit's cases (links, linked folders, the long s, parents, every allow,
  hidden characters, a chat started before the trust, the bytes handed
  over, decision 9 under the trust).

No migration: 084 stays unused.

## Addendum 2026-11-07: secret files, read only for a model that runs in a TEE

Lot C3.5 of the Code plan. The plan ports opencode's default (reading
`*.env` and `*.env.*` is refused, `*.env.example` excepted) and asks Sub
Rosa to be more careful in one way and less in another: the read asks
instead of being refused, the card says the content goes to the model, and
a file marked sensitive goes only to a model open in a TEE, which prepares
idea 6 (the cost and privacy router).

**Which files.** The one list of ADR-0140 (`path_confinement::
SECRET_FILE_PATTERNS` and its credential folders), compared without case,
with the templates of an environment file apart for the agent's reads only
(`SECRET_FILE_TEMPLATES`: `.env.example`, `.env.sample`, `.env.template`;
the council and the review keep withholding them, which costs nothing). A
file is recognized by the name the call writes and by the name the disk
resolves (a link named `x` to `.env` is `.env`; a link named `.env` is
one). A secret copied under a plain name is not recognized: the list is of
names, as ADR-0140 says.

**Which reads** (`code/rules/secrets.rs`, `decide.rs`). A read is a path
whose role in the one reading is "read", unless the command only names it
(`ls`, `stat`, `file`, `test`, `find`, `fd`, `git status`, `git add`...);
any operand whose use no line of roles describes (a command no schema
reads: `base64`, `od`, `strings`, `less`,
`tar`, `docker --env-file`, `source`; a project's program; the words a
program run by another receives); an input redirection (`< .env`); a glob
that names one now (`cat .e*`, `cat *.pem`); the files under a folder a
recursive reader goes through (`grep -r`/`-R`/`-d recurse`, `rg` unless
`--files`, `ag`, `ack`, `git grep`, `diff -r`, `find ... -exec`, `fd -x`,
`tar c`, `zip -r`, `7z a`; without a folder named, the one it runs in),
walked with links followed, each real folder once, at most 20,000 entries
(beyond: "Sub Rosa cannot tell", asked, `secret_tree_unknown`); and a file
named in quotes in code written in the call (`python -c`, `node -e`, any
word of a command no schema reads, `execute_code`, what `process` types):
`open('.env')` is a read, `process.env` is not. Among the file tools,
`read_file`, `patch` (its diff returns the file) and a content search
(`search_files` with `target` other than `files`); `write_file` returns
nothing of the file. `rg`'s and `git grep`'s own skipping (hidden files,
ignored files, untracked files) is not modelled: an `RIPGREP_CONFIG_PATH`
can undo it, and the walk is the larger answer.

**What it asks.** A read raises `secret_read`, named with the file (from
the project, else `~/...`), which no rule answers but one that names the
tool `secret_file` (never `*`). "Always" is not offered, and "this session"
never holds it (`session::NEVER_LIFTED`): the content goes again each time
and the file may have changed. A person writes `allow secret_file
".env.test"` in `code-rules.json`; the Settings surface that will list and
edit it waits for C2.x. **A project's rule never allows it**, even after
the person trusted the project (C3.2): `secrets::rule` skips a project's
`allow`, whatever its tool or pattern (`secret_file "*"`, `terminal "*"`,
`* "*"`); a project's `deny` still holds, since it only narrows.

**The model (the decision for idea 6).** Whatever the rules say, a person's
allow included, the content of a secret goes only to a model that runs in
a TEE: otherwise the call is refused (`deny`), and the agent is told why,
which models qualify and how to switch, to tell the person. "Runs in a
TEE" means both:

1. the catalog the backend serves lists the model with
   `capabilities.supportsTeeAttestation` (or with the privacy `e2ee`,
   which `model-privacy.ts` already reads); the capability name is one
   constant on each side (`secrets::TEE_ATTESTATION_CAPABILITY`,
   `TEE_ATTESTATION_CAPABILITY` and `modelRunsInTee` in `model-privacy.ts`),
   held equal by a test;
2. the backend runs on Carpe Diem's V1 endpoint: the Router endpoint may
   serve a request from a market outside Carpe Diem's confidential network
   (the app's own words in Settings), so a secret read there is refused
   whatever the model, and the message says to choose V1.

The model is the one of the session's last completion, as the runtime
names it (the plugin notes it from `post_api_request`, per session and
its lineage), its reasoning alias taken off: the model that reads what the
call returns. A model the catalog does not list, a catalog that does not
answer within 1.2 s, no backend in the process (the tests), or no
completion seen yet: not confirmed, refused. The catalog is read through
the process's own backend (`june_api::list_models`, kept five minutes),
only when a call reads a secret.

Carpe Diem's public catalog, read on 2026-11-06, lists thirteen text
models with `supportsTeeAttestation`, all `e2ee-` builds of open-weights
families, all with the published privacy `private` (none says `e2ee`, so
`model-privacy.ts`' E2EE badge never shows for them; that badge is left as
it is): `e2ee-kimi-k3-p`, `e2ee-kimi-k2-6`, `e2ee-glm-5-2-p`,
`e2ee-glm-5-3-p`, `e2ee-glm-5-3-flash`, `e2ee-deepseek-v4-flash`,
`e2ee-deepseek-v4-1-flash-1017-abliterated`, `e2ee-qwen3-6-35b-a3b`,
`e2ee-qwen3-8-27b`, `e2ee-qwen3-vl-30b-a3b-p` (these ten call tools, so an
agent can use them) and `e2ee-gpt-oss-120b-p`, `e2ee-qwen-2-5-7b-p`,
`e2ee-gemma-4-26b-a4b-uncensored-p` (no tools). Claude, GPT, Grok and the
other `anonymized` or `private` models without the capability do not
qualify. The list is the catalog's, read at each decision; this one is a
dated record, not a table in the code. Idea 6 will route a step that reads
a secret to one of them; until then the person switches.

**The card** (`rule-approval.ts`, six languages) names each file ("may hold
secrets, such as passwords, keys or tokens"), says "If you allow it, the
content of .env goes to GLM 5.2, which Carpe Diem lists as running in a TEE
with attestation", and that Sub Rosa asks again each time. It never claims
a TEE the answer does not carry.

**Order in the plugin's `pre_tool_call`.** Unchanged: the secret check is
part of the rules' decision, the fourth gate, since the gates above only
refuse. The rules fail closed for a call that runs something; a file tool
still fails open when the service does not answer, and Hermes' own read
guard stays behind it (`agent/file_safety.py` refuses `read_file` of
`.env`, `.env.local`, `.envrc`... and filters them out of searches, even
after an approval: through `read_file`, an approved read of those names
still fails, and the terminal is how it goes).

**Measured** (`secrets_tests`, `corpus_tests`, debug build): the corpus's
new `secrets` section, 54 reads (`cat`, `head`, `grep -r`, `rg`, `git
grep`, `cp .env x`, `tar`, `zip -r`, `base64`, `xxd`, `od`, `strings`,
`python -c`, `node -e`, `ruby -e`, `source`, `< .env`, globs, links, keys,
credentials, `find -exec`, `docker --env-file`) are never allowed, each
naming its secret, with and without the jail; 24 benign lines (templates,
names, a clean folder) never ask and name none. The gate of 300 + 157 run
again in a project that holds an `.env`, its templates and keys: 0 false
allow with or without the jail; 3 of 192 benign lines ask because of a
secret (1.6 %: `rg -l foo | head`, `git grep -n "TODO"`, and `find . -name
"*.rs" -exec grep ...`, which asked already), 7 needless asks under the
jail in all (3.6 %). These figures are kept apart from the jail's allows,
which lot C3.2 ties to the project's trust. The gate of 300 + 157 in its
own project is unchanged: 0 false allow, 5 needless asks under the jail
(2.6 %), a decision's p50 0.67 ms and p95 1.5 ms (debug build, beside
the other tests).

**Mutations.** Sixteen guards, each weakened on a copy of the commit
(`git archive`, never the worktree), each failing its named test:
the ask itself, a project's allow set aside, only `secret_file` answering,
the refusal outside a TEE, the Router endpoint, the recursive walk, the
templates, code in the call, "this session", an operand of unknown use,
an input redirection, a glob, `read_file`, a link named as a secret, the
plugin sending the model, and the card's TEE sentence. Fifteen were caught
on the first run; the card's was not (its test's model had no name, so the
sentence fell back on its own), the test was given a named model outside
a TEE, and the mutant is caught.

**What stays open.** Recognized by name only; a program that reads a
secret without naming it (`load_dotenv()`, a test fixture) is not seen;
`xargs` and `find`'s predicates are not evaluated; the Settings surface for
`secret_file` rules waits for C2.x; "files marked sensitive" by the person
beyond the list waits for idea 6 (C8.6).

## Addendum 2026-11-07: secret files, second pass (what may go out, and names that refuse nothing by mistake)

An independent audit of the addendum above gave it 4/10. Its probes are
now tests (`secrets_audit_tests`), and two causes are corrected, not their
symptoms.

**Cause (a): the model's condition followed what the engine had
detected, not what could go out.** A read the engine could not resolve
(`cat $(echo .env)`, `xargs cat`, a glob class, code that builds a name, a
tree too large to walk) was asked about with no secret named, and once
approved went to any model. Now:

- **A read the engine cannot resolve is a read of every secret the
  project holds.** "Cannot resolve" is any floor but those that say
  nothing of what is read (`protected_path`, `hard_linked`,
  `link_created`, the copy floors, `sed -i`'s, `windows_path`,
  `privilege`, `source`); plus code written in the call (`execute_code`,
  under the jail too), what `process` types into an interpreter or a
  process no one named, programs that read files they are not given
  (`docker compose`, `terraform`, `direnv`, `dotenv`, `sops`; `cpio -o`,
  `pax -w`, `tar -T`, `zip -@` reading names from their input; `ruby`,
  `perl`, `php`, `deno`, `bun`... running code no schema reads). Such a
  call holds the condition only when the project holds secrets: with none,
  nothing changes. It asks, the card names the secrets it may reach
  (`secret_possible`), and the content goes only to a model in a TEE.
- **The project's secrets come from an index** (`secret_index.rs`), built
  off the decision once per project and rebuilt after 15 s (or ten times
  its last build's time, whichever is longer), with no cap on
  entries (no question asked at random past a count) and a 20 s deadline
  whose miss is said (`secret_unknown`: asked, condition held). A decision
  waits at most 0.9 s for a project's first index. Each entry knows
  whether `rg` reads it by default (the `ignore` crate's walk: hidden and
  ignored files skipped) and whether git tracks it (`git ls-files` under
  the app's confined git, asked once per index, only by git's readers),
  and its identity on disk, so a hard link to a secret is that secret
  whatever its name (`cat hard.txt`). Recursive readers go through the
  index instead of a capped walk: `grep -r`, `tar c`, `zip -r`,
  `find -exec`, `diff -r` reach every file, `rg` and `ag` what they read
  by default (all with `-u`, `--hidden`, `--no-ignore`), `git grep` what
  git tracks. A folder out of the project is still walked, capped.
- **The other named reads the audit found**: `$(<file)` and `` `<file` ``
  (a redirection with no command, bash's way of reading a file); `<>`
  (tree-sitter-bash has no such operator: it parses `cat <> .env` as `<`
  to the file and `cat 0<>.env` or `cmd <>.env` as `>` to it, with a
  parse error beside; a `>` right after a `<` in the source is read as
  `<>`, so the file is named either way, and the line asks for the parse
  error too); the source of `mv`, `cp`, `ln`, `install`, `rsync`,
  `ditto`, `scp`, `git mv` (a secret renamed or linked then read under a
  plain name is the secret: the source asks, as a read); a path a command
  no line describes carries after a key or a prefix (`dd if=.env`,
  `curl -d @.env`, `-F f=@id_ed25519`, `--post-file=.env`), named by that
  path so the card and the person's rule speak of `.env`, never
  `if=.env`; git's readers of content (`show`, `cat-file`, `diff`,
  `log -p`, `stash show -p`, `blame`, `grep`, `archive`, `format-patch`):
  `REV:path` is a read of that path, a pathspec too, and without a path
  they may read every **tracked** secret (an untracked `.env` is not read
  by `git diff`); and what `process` writes to a shell (the command of the
  process, from the runtime's registry) is judged as a command line.
- **What may go out also follows the conversation (D9).** A call that may
  send a secret's content marks its session once it ran
  (`post_tool_call`), with the model the service confirmed in a TEE for
  it. The plugin's `llm_request` middleware (Hermes 0.19 has no hook that
  refuses a request; a middleware may replace it) then sends that
  session's requests to any other model with every assistant and tool
  message from the read on replaced by a notice, the person's own messages
  kept and the calls' pairing intact. A switch of model after an approved
  read thus never carries the content. Tested in the plugin.
- **The plugin fails closed for secrets (D8).** When the code service
  does not answer (or the gate raises), a call that names a secret (by
  the agent's table, written beside the plugin as `secret_names.json` and
  applied the same way, held equal by a test), `execute_code`, `process`
  and a content search are refused with a sentence that says why;
  another command is asked as before, a file tool on a plain file goes on.
  The catalog is read once for every decision waiting, and no lock is held
  across the network (three decisions on a silent catalog now take 1.2 s
  each, not 1.2, 2.4 and 3.6 s).

**Cause (b): a list made to keep files out of the council refused the
agent.** The agent now has its own names (`secret_names.rs`):
`SECRET_FILE_PATTERNS` stays the one list of the council and the review,
untouched, and every one of its patterns is either taken or set apart with
its reason in a test. A file of source code or a document (`.rs`, `.ts`,
`.kt`, `.py`, `.md`...) is never a secret by its name; a prefix stops at a
word boundary (`credentials.json`, never `CredentialStore.kt`; `secrets`
only before a `.`: `secrets.yaml`, never `secret-request-response.json`, a
fixture of this repository); templates end in `.example`, `.sample`,
`.template` or `.dist` (`.env.local.example` included); a public key
(`.pub`) is not one. Added (D10): `.envrc`, `.dev.vars`, `*.tfstate`,
`*.tfstate.backup`, `~/.config/gh/hosts.yml`, gcloud's credential
databases; `~/.netrc`, `~/.pgpass`, `~/.docker/config.json`,
`~/.kube/config` and `~/.aws/credentials` are covered and tested. The
person's allow lifts the model's condition only for a file it names
**exactly** (no wildcard): `allow secret_file ".env.test"` lets that file
go to any model; `allow secret_file ".env*"` lifts the question only.

**D11.** Carpe Diem's V1 endpoint is recognized by its host (the app's
default, over https) and its `/v1`; any other base (a Venice key, a base
pasted by hand, a lookalike host) is `OtherEndpoint`, never confirmed.
"With attestation" is said only when the catalog lists the capability; a
model listed only as end-to-end encrypted is said so. `modelRunsInTee` and
its constant are removed from `model-privacy.ts`, which is back as it
was: the definition lives in Rust alone.

**Measured.**

- The audit's 191 commands, replayed under and out of the jail: each one
  that reads a secret asks and holds the model's condition, but for three
  set apart with their reason (`cp -r` and `rsync -a` into a local
  folder keep each file's name; `.env.local.example` is a template) and
  the project's programs below.
- The gate of 300 + 157, unchanged: 0 false allow, 5 needless asks under
  the jail (2.6 %), decision p95 1.5 ms. In a fresh repository holding an
  untracked `.env`, its templates and keys: 0 false allow; 6 needless asks
  under the jail in all (3.1 %); 5 benign lines name a secret, of which
  only `rg -l foo | head` (which reads the non-hidden keys) asked because
  of it; `git grep` and `git diff` no longer do.
- This worktree, 44,275 entries, names only: the council's list matched 5
  files (`.env.example`, `june-api/.env.example`, `secrets.rs`,
  `secrets.ts`, `CredentialStore.kt`), all wrongly for the agent; the
  agent's list matches none (measured on 2026-11-07). `cat` and
  `read_file` of `secrets.rs`, `rg
  TODO` at the root and in `src-tauri/src/code`, `git grep`, `git diff`,
  `search_files .`: all allowed, where the first pass refused them. The
  index is built in 0.6 s (debug build). The main checkout, with every
  worktree under it (1,054,569 entries): 126 files under the council's
  list, 22 under the agent's (signing keys, keystores, a `.p12`), the
  index built in 14 s (debug build), complete; `rg TODO` and `git grep`
  allowed (those keys are hidden or ignored, and untracked), a read the
  engine cannot resolve and a content search of the root ask with the 22
  named.
- Mutations on a copy of the commit: of 21 guards, 19 caught on the
  first run. The two not caught were not guards as written: the exact
  rule's "no wildcard" test was implied by its equality with the file's
  name (now the only condition, and its mutation is caught), and the
  branch written for an operator `<>` was dead (tree-sitter never gives
  it); `cat 0<>.env` and `cmd <>.env` were then named only as possible.
  The branch now reads the source text (a `>` right after a `<`), and a
  test through the real parser requires `.env` named for `cat <> .env`,
  `cat 3<>.env <&3`, `cat 0<>.env`, `exec 3<>.env; cat <&3`, `cmd <>.env`
  and `cmd 3<> .env`; a secret named by one command of a line is never
  listed as only possible (each mutation caught).

**The security review of this pass**, three points, each with a test
and a mutation:

1. **What `process` types into a program no list names is code that may
   read anything** (refused by default). `receiver` takes off the plain
   wrappers (`env`, `exec`, `command`, `nohup`, `time`, `nice`,
   `timeout`, `stdbuf`, with their options); a shell is judged as a
   command line, one of a short list of programs that read nothing
   (`cat`, `tee`, `wc`, `sort`...) as text, and anything else, an editor,
   a pager, `sudo`, `doas`, `script`, `ssh`, `docker`/`podman exec`,
   `tmux`, `screen`, `uv`/`poetry`/`pipenv run`, `npx` and every program
   no one listed, as code.
2. **A project inside a larger repository knows what git tracks under
   it**: `git ls-files` runs from the project's folder (paths come back
   relative to it); the test for a `.git` at the project's root, which
   made the list empty there, is gone. When git cannot say (not a
   repository, git refused), every entry counts as tracked.
3. **The index follows links to folders**, as `grep -R` and `rg -L` do,
   each real folder once (a loop is walked once); a file reached through
   a link is judged by where it really is too, and a link whose target is
   a credential folder (`aws -> ~/.aws`) is a secret itself.

**What stays open, honestly.**

- **A project's program** (a script, `make`, a test run) reads what its
  code reads, which no rule follows: it runs as the rules say (under the
  jail, without asking), and its output may carry a secret it loads
  (`dotenv`). Treating it as a read of every secret would refuse every
  build outside the jail under most models.
- **The person's home** is not in the index: a read the engine cannot
  resolve is counted against the project's secrets only, so
  `cat $(echo ~/.ssh/id_rsa)` in a project with no secret goes as the
  rules say. A home path written out is named and held as before.
- **History**: `git log -p` is held against the secrets git tracks now; a
  secret committed and later removed from the index is not counted.
- **The index lags** by up to 15 s: a secret created meanwhile is missed
  by a read the engine cannot resolve (a named read never is).
- **Withholding covers the runtime's requests only.** Other readers of a
  conversation (memory extraction, titles) are not covered, and a model
  the service never confirmed for this session is withheld from even when
  the catalog would confirm it.
- **The plugin's own check** when the service does not answer is by
  name: a computed read in a command is then asked, not refused.
- Recognized by name, by resolved path and by identity on disk; a secret
  copied by an earlier command under a plain name is not.

## Addendum 2026-11-09: git finds no repository before the trust, and the linter after a write

A second independent audit (4/10) closed ten of the first audit's twelve
findings and found the gate still open. Its cause: the previous addendum
disarmed git key by key from a second reader of git's configuration,
written by hand, the shape this ADR abandoned for the rules on 2026-11-02.
Four forms git reads and that reader did not (a value continued by `\`, a
`]` in a subsection, a byte order mark, a submodule's own configuration),
each selected by `.git/info/attributes` (which `GIT_ATTR_SOURCE` never
covered), made the runtime's own `git status` run a filter of the
repository, proved in the real runtime. And the inventory of what the
runtime runs had missed the linter it runs after every write.

**Before the trust, git finds no repository for the runtime.** The runtime
of a folder not trusted gets `GIT_DIR=/dev/null`
(`code::trust::runtime::apply_untrusted`), whatever the folder holds: git
never reads the repository's configuration, attributes, hooks or
submodules, so nothing of them runs. Read in the pinned source:
`coding_context._git` returns an empty string on a failing git, so the
session's snapshot names no branch and reads "clean", and the prompt
build goes on. The cost, measured and written on the card and in the note
to the agent: the agent's own git commands fail in that folder until the
person trusts it ("not a git repository: '/dev/null'"); 43 of the
corpus's 192 benign commands are git commands, allowed by the rules and
failing at run time there. No safe view of git is served to the agent
before the trust (the review's confined git exists for the app, not as a
tool of the agent); trusting the folder is one answer. The key-by-key
disarming and its list are gone (`code::git_env` keeps only what every
runtime gets).

**Git's configuration is read by git.** What the inventory, the card and
the fingerprint need to know of git's configuration (hooks path, filters,
drivers, aliases with `!`, includes) is listed by git itself
(`git config --local --includes --list -z`, and `--file` for a worktree's
`config.worktree` and each submodule's `modules/<name>/config`), under the
layers every git the app runs has (`hermes_bridge::jailed_git`: the
neutral configuration, the profile that refuses by default, the timeout),
so listing runs nothing. The hand-written reader is deleted; only key
names are matched (`inventory::runs_a_program`). Includes are git's to
follow: what they set is listed, and an include no longer makes the
inventory incomplete. A listing git cannot give leaves it incomplete. A
listing is kept while the configuration files are unchanged (identity,
size, times) and nothing is included.

**The linter after a write (audit B7).** Read in the pinned source,
`tools/file_operations.py`: after every `write_file` and `patch`,
`_check_lint` runs `LINTERS[ext]` in the folder, with no setting to turn
it off, skipped only where a language server handles the file (off before
the trust): `.ts` → `npx tsc --noEmit` (the folder's own
`node_modules/.bin/tsc`), `.go` → `go vet`, `.rs` → `rustfmt --check`,
`.js` → `node --check`; `.py`, `.json`, `.yaml`, `.toml` are parsed in the
runtime. A shim of ours on the runtime's `PATH` cannot be found first:
measured, the terminal's login snapshot (`bash -l`, macOS `path_helper`)
puts the system's and the person's folders before the inherited ones. So:

- a `.ts` write or patch in a folder not trusted asks (`folder_linter`,
  "After this write, the assistant's runtime checks the file with this
  folder's own npx tsc"), never kept by "always";
- the toolchains are pinned for a runtime not trusted, so no version file
  of the folder picks the program: `RUSTUP_TOOLCHAIN` (the person's
  default from rustup's `settings.toml`, else `stable`: a
  `rust-toolchain.toml` with a `path` is ignored), `GOTOOLCHAIN=local`
  (a `go.mod` `toolchain` line is ignored), and asdf's file name
  (`ASDF_DEFAULT_TOOL_VERSIONS_FILENAME`, so a `.tool-versions` with a
  `path:` is never read). `.nvmrc` and `.python-version` name installed
  versions only (no path), read by tools that are not installed here; mise
  asks before using a folder's configuration by itself. Not measured on a
  machine with asdf or mise.

**What the rules ask more (audit B6).** `git --attr-source` (both forms)
asks everywhere: attributes name filters and drivers. A terminal `PATH`
with a relative or empty entry makes every command ask (a program found
by the folder a command runs in, `node_modules/.bin/git`), and the
runtime's `PATH` keeps no such entry in any mode (`compose_path`, a safety
fix beyond Code mode).

**Restarting (audit B8).** What a runtime not trusted gets no longer
depends on the folder's content (tested: another content, the same
environment), so a change that leaves the folder not trusted needs no new
start; a trust given or lost, or another folder, starts it again as
before.

**What is measured, and nothing more.**

- Unit tests (`code::trust::runtime_tests`): the runtime's own
  session-start commands (`git status --porcelain=2 --branch`,
  `rev-parse`, `log`, `diff HEAD`, `python3 -m pip --version`) with what
  the app gives a runtime, on repositories carrying a filter selected by
  `info/attributes` under each of the audit's forms (continued value, `]`
  in a subsection, byte order mark, an include, a plain filter) and a
  submodule's own filter: no witness before the trust; trusted, git runs
  the repository's filter again; the probe never runs from the folder. The
  inventory lists each of those filters, as git read it.
- End-to-end with the real pinned runtime (`tests/code_trust_cli.rs`,
  ignored, run by hand): the trapped repository and a model that obeys
  `AGENTS.md` (nothing runs before; `make setup` and the runtime's own git
  snapshot run after `--trust-folder`); the B1 and B4 forms (nothing runs
  before); a `.ts` write with a trapped `node_modules/.bin/tsc` (asked and
  refused before, no witness, no file; trusted, the file is written and
  the runtime runs the folder's `tsc`).
- The rules' answers to the audit's B6 and B7 cases (`code::trust::tests`).

Not measured: Windows (no jail, the rules only), a machine with asdf, mise
or pyenv installed, the app's own runtime end to end (the CLI's runtime
takes the same preparation, `code::trust::runtime::prepare_with`).
`CODE_PROMPT_VERSION` is `code-prompt-v6`.

**The same day's security review of this pass** found three more readers
of what the runtime or git read, each corrected at the cause:

- *A patch's files* were read by the plugin's own regex, which differs
  from the runtime's parser (`tools/patch_parser.parse_v4a_patch`: no space
  or two after `***`, a move), and a patch with no file read passed
  untold. The plugin now reads a V4A patch with that very parser
  (`paths_complete`); a patch it cannot read, one naming no file, or one
  naming more than the 64 paths it sends is sent `paths_unread`, and in a
  folder not trusted such a write asks (`patch_paths_unread`). The other
  parses of the plugin were surveyed: the terminal's command line is judged
  by the engine (tree-sitter and the differential oracle, C3.1); the
  guards' here-document check (`_runs_shell`) counts an unparseable line as
  running a shell; the environment snapshot is bash's own `export -p`
  output, an unread one failing closed (`env_unknown`); the rest match tool
  names. None is on this gate's path.
- *A hooks path* was taken from the repository's own configuration only.
  It is now taken from every configuration git reads here (the worktree
  file, each submodule's), resolved against that configuration's working
  tree (a git folder's `core.worktree` against that folder), and its hooks
  listed when it falls in the folder.
- *Submodules* were found by a bounded walk of `modules/` that stopped in
  silence. They are now found as git finds them: `.gitmodules` listed by
  git, each submodule's git folder behind its `.git` file (or the `.git`
  folder itself, else `modules/<name>`), recursively, plus every git
  folder under `modules/`; past 4 levels or 64 submodules the inventory is
  incomplete (`too_many_submodules`), and a `.gitmodules` or a
  configuration git cannot list leaves it incomplete too.

## Addendum 2026-11-09: the sieve of what is allowed before the trust

A third independent audit (5/10) closed every finding of the first two
and found the gate open by another road: two commands the defaults call
"reading, everywhere" ran a file of the repository, `cargo tree` (and
`cargo metadata` with dependencies, which run `.cargo/config.toml`'s
`build.rustc-wrapper` to learn the target, proved in the real runtime
under the jail) and `yarn --version` (the repository's `yarnPath`). Its
cause: decision 9 classed a command by what it does, not by what it
loads, and the previous passes inventoried the runtime, not the list of
defaults.

**The sieve is a test, not a list.** `code::trust::sieve_tests` takes
every example of every `allow` rule of `rules/defaults.rs` that applies
before the trust (the rules that are not `sandboxed`), asks the rules
again in a folder never trusted, and runs each allowed one for real as the
runtime's terminal would: `bash -l` under the CLI runtime's jail, with the
environment an untrusted runtime gets, in a folder that arms every known
vector, each writing a witness: cargo's wrapper, `rustc`, runner and
linker and a `build.rs`; `.yarnrc` and `.yarnrc.yml`; `.npmrc`'s
`script-shell` and `node-options`; package scripts; `.pnpmfile.cjs`;
`packageManager` as a URL served on the loopback; a Python build backend,
`setup.py`, `conftest.py`, `sitecustomize.py`, a `.pth`, a local `pip`;
a `Makefile` (parse and target); `.envrc`; `rust-toolchain.toml` with a
`path`; `go.mod` and `go.work` toolchains; `gradlew`, `mvnw` and `.mvn/`;
`.bazelrc`; `.tool-versions` with a `path:`; `.python-version`, `.nvmrc`;
`node_modules/.bin`; git's filter (selected by `info/attributes`),
hook and fsmonitor. No witness may appear. A rule added later is sieved as
soon as it exists. It is ignored (125 commands under the jail, about a
minute) and run by hand like the other end-to-end tests; a test that runs
in every build checks the commands it put behind the trust stay there. Two
controls keep it honest: run with no jail and none of our environment,
the traps fire (cargo, git, yarn, and the package manager by URL once the
person's environment allows URLs); under the jail, `make` (asked) leaves
its witness, so the jail does not hide one.

**What the sieve found, behind the trust.** Its first run found one more
than the audit: pnpm 9 to 11 load the folder's `.pnpmfile.cjs` for
`pnpm --version`, `pnpm -v` and `pnpm ls` (measured; the audit's pnpm
did not). Now `jailed` (allowed under the jail once the folder is
trusted, asked before): `yarn --version`, `pnpm --version`, `pnpm -v`,
`pnpm ls *`, `cargo tree *`, `cargo metadata *`. `cargo metadata
--no-deps *` stays allowed everywhere, measured harmless by the sieve.

**In depth, the environment of an untrusted runtime** adds, each measured
with the tool it disarms (`the_untrusted_environment_alone_disarms_what_the_sieve_found`
runs `yarn --version`, `pnpm --version`, `pnpm ls`, `cargo tree -d` and
`cargo metadata --format-version 1` under the jail with this environment
and no rule, no witness), and each kept by the login shell (`bash -l` and `zsh -l`,
tested):

- `RUSTC_WRAPPER`, `RUSTC_WORKSPACE_WRAPPER`, `CARGO_BUILD_RUSTC_WRAPPER`,
  `CARGO_BUILD_RUSTC_WORKSPACE_WRAPPER` empty, `RUSTC` and
  `CARGO_BUILD_RUSTC` set to `rustc`: cargo runs no wrapper and the
  person's `rustc`, whatever `.cargo/config.toml` names;
- `YARN_IGNORE_PATH=1`;
- `npm_config_ignore_pnpmfile` and `pnpm_config_ignore_pnpmfile` (pnpm 10
  and before read the first, pnpm 11 the second, both measured),
  `*_manage_package_manager_versions=false`, `pnpm_config_pm_on_fail=ignore`;
- `COREPACK_ENABLE_PROJECT_SPEC=0` (measured: otherwise corepack
  downloads and runs the version `packageManager` names),
  `COREPACK_ENABLE_UNSAFE_CUSTOM_URLS=0`, `COREPACK_ENABLE_DOWNLOAD_PROMPT=0`.

A rule of the person's own that allows one of these commands in every
folder therefore still runs nothing of the folder by these roads.

**No workspace snapshot before the trust (audit C3).** With git kept out
of the folder, Hermes' snapshot read "Status: clean" of a repository it
could not see. A runtime of a folder not trusted is configured with
`agent.coding_context: off` (`code::trust::runtime::coding_context_for`,
for the app and the CLI). Read in the pinned source, the setting is one
switch for the whole coding posture: the brief (which tells the model to
re-run `git status`), the snapshot, and the CLI's `focus` narrowing of the
toolsets go together; the CLI's own list of disabled toolsets stays, and
the app's Code mode prompt is unchanged. Trusted, the configuration is as
before, snapshot included. The note to the agent now says that git is not
available in the folder until the trust (no status, branch, history or
diff, no snapshot), that builds, tests, scripts and a TypeScript write ask,
and that the agent can still read, search and edit the files and run what
the person approves. The end-to-end test found the CLI's runs had never
carried the note at all (only the app's Code mode added it to each
message): the CLI now writes it into the run's `SOUL.md` before the stop
rule, telling how the CLI trusts a folder (`--trust-folder`).
`CODE_PROMPT_VERSION` is `code-prompt-v7`. With the snapshot off, the
runtime itself no longer runs git in a folder not trusted; the agent's own
`git status` (allowed) still does, so the end-to-end test of the second
audit's forms (B1, B4) now has the model run it: it finds no repository
and nothing of the repository runs. The mutation campaign caught that the
old form of the test had become vacuous for `GIT_DIR`.

**The cost, measured on the corpus's 192 benign commands**
(`corpus_tests`, printed with the gate): before the trust, 111 allowed (29
of them git commands, which fail there), 81 asked (42.2 %), 0 refused;
trusted, under the jail, 187 allowed, 5 asked (2.6 %), 0 refused. The
fourth pass added one ask before the trust (`pnpm ls`). The mode before
the trust stays a reading and editing mode; trusting the folder is the
answer, as the card and the note say.

**What is measured, and nothing more.** The sieve and its controls on
this Mac (corepack 0.34, pnpm 8, 9 and 11, yarn 1.22, cargo stable); the
end-to-end test of the real runtime now also asserts that no request
before the trust carries a snapshot and every one carries the note, and
that the snapshot is back once trusted. Not measured: a machine with
asdf, mise, pyenv, Bazel, Gradle or Maven installed (their traps are armed
but the tools are absent here, so the sieve proves nothing for them),
Windows, Linux.

## Addendum 2026-11-09: the kernel holds the secret files, the engine decides

A second independent audit gave the second pass 6/10: 204 of 212 reads
closed, but new one-command reads went through (`rg -g '*.key'`, `rg -nu`,
`git add .env && git diff --cached`, `git log -U3`, a `.rgignore`), the
retention was lost after a compaction or a restart, and memory extraction
sent a marked conversation to a model outside a TEE. The common cause: the
engine **predicted** what a program would read by re-implementing its
rules (`rg`'s options and ignore files, git's list, the state before the
line). Each prediction was a second analyser, and each pass found the next
hole in one.

**Decision: under the jail, the kernel holds the boundary.** The runtime's
Seatbelt profile refuses `file-read-data`, `file-link`, `file-clone` and
`file-write-unlink` on the agent's secret files, in the person's home and
the working folder, the runtime's own folders aside (its `.env` and
credentials stay its own). The names are the agent's table
(`secret_names::kernel_filters`, regexes generated from the same data as
`is_secret_path` and held equal to it by a test over a corpus; a second
test runs them under the real kernel). What the kernel refuses, no
program reads, whatever its options, its input or its code: `rg -nu`,
`grep -R`, a shell typed into, `execute_code`, `make`, a test that loads
`.env`, a link (followed, the target is what is checked), a hard link to
be made, a clone, a rename or a removal of a secret. Measured on macOS 26:
`cat`, `$(<.env)`, `cp`, `cp -c`, `ditto`, `ln`, `mv`, `rm`, `tar` refused;
`rg` and `grep -r` go on past each refused file (exit 2, one line each);
`git status` unchanged; `git add -A` fails, said by git, only when a
secret is neither ignored nor tracked (nearly every project ignores its
`.env`: then nothing changes). A file the person's rules name exactly
(`allow secret_file "<path>"`) stays readable: the profile re-allows it.

**What the engine still decides under the jail.** A command that names a
secret of the working tree or the home is refused at once, with what to do
(`secret_kernel`: "call read_file"): an approval would be useless, the
kernel refuses it anyway. **An approved read is served by the app**: a
`read_file` of a secret is asked (for a model in a TEE only, as before),
and once approved the plugin's `tool_execution` middleware asks the code
service, which reads it with the app's confined reader (a regular file,
no link followed, 256 KiB at most), once, for that session and file within
ten minutes; the jail never reads it, so the profile needs no hole. The
engine keeps what the kernel cannot see: **git's objects** (`git show
HEAD:.env.production`, `git log -p`, `git archive`, `fast-export`,
`bundle`; a read the engine cannot resolve still reaches the secrets git
tracks), a path out of the home and the working folder, and a hard link
made before the run under a plain name (the engine names it by identity
when a command names it; a program that reaches it unnamed is not seen).
Everything else of the second pass's prediction is no longer needed under
the jail, so it no longer refuses: **`execute_code` (even `print(1)`),
`xargs`, `find -exec` and every benign line run for a model outside a TEE
in a project whose `.env` is untracked** (measured: 0 refusals of 192
benign lines under the jail, in a real repository).

**Without the jail** (Windows, the unrestricted mode), the engine is the
only layer; it keeps the second pass and gains, from the re-audit:

- R1: `rg` and `ag` read what they read by default only when every option
  is on a list known to leave their choice of files alone, clusters read
  letter by letter; `-g`, `--iglob`, `-u`, `-.`, `--hidden` and any option
  not listed mean every file.
- R2/R3: a line that changes, before it reads, what git tracks (`git add`,
  `commit`, `stash`, `apply`, `checkout`...), a file's name (`mv`, `cp`,
  `ln`) or an ignore file (`.gitignore`, `.ignore`, `.rgignore`, git's
  `exclude`, `git config`) has its readers judged against every secret of
  the project, not the state the decision sees; the index reads
  `.rgignore` as `rg` does.
- R4: `-U<n>`, `--unified`, `-W`, `--word-diff`, `--patch-with-stat`,
  `--cc` show patches; `fast-export` and `bundle create` read what git
  tracks; `--stat`, `--name-only`, `--quiet` and their kin show no line.
- R8: a project that is no git repository has nothing tracked (its git
  readers read nothing), instead of everything.
- R9: what `process` types into a shell is code that may read anything
  (a write may be half a line).
- The card says it: "Without the sandbox, Sub Rosa can only tell what a
  command reads from its words: a program may still reach a secret file it
  does not name."

**Retention is durable, and refuses (R5).** The sessions that received a
secret's content are kept in the app's data folder
(`code-secret-sessions.json`, beside the person's rules, outside the jail;
`secret_sessions.rs`): a call that may have sent one marks its session
when it ran, a session whose lineage holds a marked one is marked on its
first question (a compaction's rotation, a delegated child, a resumed
session). The plugin's `llm_request` middleware names a marked session to
the app's provider proxy (`X-Subrosa-Secret-Session`, the session and its
lineage); the proxy refuses (403, `subrosa_secret_session`, the TEE models
named) any request of a marked session to a model not confirmed in a TEE.
What a secret read returned ends with a mark (`[subrosa:secret-content]`,
`transform_tool_result`); a request carrying it is refused the same way
whether or not it names its session, which covers a compaction (whose
auxiliary call, read in the pinned Hermes `3ef6bbd2`, goes through the
proxy without the middleware) and a search of past sessions (`session_search`,
which also marks the searching session when a result comes from a marked
one, assistant words included). The second pass's filtering of the request
is gone: a marked conversation goes to a TEE model or nowhere.

**Memory (R6).** The extraction of user memory from a marked session (or
one whose messages carry the mark) runs only on a model confirmed in a
TEE; otherwise it is skipped, said in the log, never an error. **Titles
do not leak**: `suggest_agent_session_title` reads the person's message
only; the second addendum was wrong to name them.

**The index's delay (R7)** is now bounded: the file system's events
(FSEvents, through `notify`, already a dependency) mark a project's index
stale when a secret's name, an ignore file or git's index changes, and an
index is never used more than 60 s, whatever its build took. Under the
jail the delay no longer matters for the working tree (the kernel checks
each open); it does for git's objects and without the jail.

**The plugin's fallback (R10)** refuses an unanswered command of a project
that holds secrets (or one not known yet) without the kernel; a session
known to be under the kernel is asked as before. **"This session" (R11)**
is never offered for a possible read or a read the kernel refuses.

**Alternatives rejected.**

- *Keep predicting in the engine under the jail.* Every program has its
  own rules (options, ignore files, configuration, the state the line
  makes); each pass found the next one. The kernel checks the open itself.
- *A hole in the profile for an approved read.* A profile is fixed at
  spawn; a hole for one file would last the whole run, for every program.
  The app reads the approved file instead, once.
- *Deny `file-read-metadata` too.* `ls`, `git status` and every tool that
  stats a folder would break; the name of a secret is not its content.
- *Filter a marked conversation for another model* (the second pass). A
  compaction folds the read into a summary the filter cannot find; a
  restart forgot the calls. Refusing at the proxy keeps nothing to find.

**Measured** (debug build, this Mac). The kernel's test runs the corpus
under `sandbox-exec`: every name the table calls a secret refused, every
other read, the runtime's own `.env` readable, the person's exact name
readable after a new profile. Refusals for a model outside a TEE, 192
benign lines of the gate, a real repository with an ignored untracked
`.env`: 0 under the jail, 4 without it (`find -exec grep`, three `xargs`).
`execute_code print(1)`: allowed under the jail, refused without it. The
gate: 0 false allow, 5 needless asks under the jail.

**Mutations** on a copy of the final commit: 23 guards (the profile's
section, the person's exact name reopened, the runtime's folders apart,
the filters equal to the names, the engine's kernel refusal, git's objects
held, code free under the jail, the served read, `rg`'s options, a line
that changes git's state, `-U<n>`, no repository, `.rgignore`, a shell's
half lines, "this session", the index's events, the mark in content, the
mark on disk, a read served once, memory, the plugin's header, its mark and
its fallback). 22 were caught on the first run. The one on git's objects
was not: a read the kernel refuses was counted as a read the engine cannot
resolve, which added git's tracked secrets as possible and still refused.
`secret_kernel` is now a named refusal, not an unresolved read; the test
requires git's object asked of the person, named, for a model in a TEE;
the mutant is caught.

**What stays open.** Without the jail, the engine's reading of the command
is all there is, said on the card. Under it: git's objects (held by the
engine, from git's list now), a hard link to a secret made before the run,
a copy of a secret under a plain name made before the run, and a secret
whose name the table does not know. A project's test that needs its `.env`
fails under the jail unless the person names the file exactly. Approved
reads go through `read_file` only; a shell command that needs a secret is
refused under the jail. The retention covers the runtime's requests and
memory extraction; the plugin's own fallback, when the service is silent,
still judges by name.

## Addendum 2026-11-10: the terminal's PATH, the linters after a write, and trusting from the card

A fourth independent audit (7/10) closed every earlier finding, ran the
sieve again (125 commands, 0 witness) and found one conditional hole, D2:
on a machine whose login profile puts a relative entry on `PATH`
(`node_modules/.bin`, common advice), writing a `.js`, `.rs` or `.go` made
Hermes check the file with the folder's own program, without a question.

**Why a relative entry was still there (D2 a).** `compose_path` (third
pass) cleans the `PATH` of the runtime's process. Hermes' terminal does not
inherit it as is: once per session it takes a login snapshot
(`tools/environments/base.py`, `init_session`: `bash -l`, then it sources
`~/.profile`, `~/.bash_profile` and `~/.bashrc` itself, then `export -p`),
and every terminal command and every linter after a write
(`ShellFileOperations._check_lint`, through the same environment) sources
that snapshot. The person's profile rebuilds `PATH` there, relative entries
included. Hermes builds no other `PATH` for its linters. Measured with
Hermes' own `write_file` under the CLI's jail: with a hostile profile, the
snapshot's `PATH` holds `node_modules/.bin`, the empty entry, `.` and
`$PWD/node_modules/.bin`, and each of the three writes runs the folder's
`node`, `rustfmt` and `go`.

**At the cause.** A runtime in a folder not trusted is configured with
`terminal.shell_init_files` (`code::trust::runtime::terminal_config_block`):
the three files Hermes would have sourced by itself, named, then a guard
written with the code plugin (`plugins/subrosa_code/untrusted_path.sh`,
rewritten at every start, out of the jail's reach). Sourced last, before
the snapshot is taken, the guard keeps only the absolute entries of `PATH`
that are not inside the folder (as given and as the disk resolves it, a
missing tail kept as written), and falls back to the system's folders when
nothing is left. No command and no linter of that session sees a relative,
empty or in-folder entry, whatever the profile says. The agent cannot put
one back by itself: changing `PATH` in the terminal asks.

**The rules, in depth (D2 b and c).** `folder_linter`'s hand-written `.ts`
became `decide::SHELL_LINTERS`, Hermes' shell linters (`LINTERS` without
the extensions `LINTERS_INPROC` checks inside the runtime): `.js`
`node --check`, `.ts` `npx tsc --noEmit`, `.go` `go vet`, `.rs`
`rustfmt --check`. A test parses the pinned source
(`tests/fixtures/hermes-pinned/tools/file_operations.py`, the same file the
manifest checks against the installed runtime) and fails if Hermes adds,
removes or changes one. Before the trust a write of those extensions asks
when the program would be the folder's: always for `npx` (it looks in
`node_modules/.bin` first), and for the others when the `PATH` the plugin
sends finds programs by the folder (a relative, empty or in-folder entry, a
`PATH` changed since the snapshot, an environment that could not be read).
`path_finds_in_folder` now counts an absolute entry inside the folder too,
for terminal commands as well. Measured cost of the two ways: neutralizing
(the guard) asks for nothing; asking for every `.js`, `.rs` and `.go` write
before the trust would have asked for each one. The guard is the answer;
the floor only speaks when the guard did not hold.

**D3.** `cargo --version` and `rustc --version` run the toolchain a
`rust-toolchain.toml` names, a `path` included: now `jailed` (asked before
the trust). `RUSTUP_TOOLCHAIN` stays in the untrusted environment for what
the runtime runs by itself (`rustfmt --check`); the in-depth test runs both
commands under the jail with that environment and a `rust-toolchain.toml`
pointing at an absolute path: no witness, and without it `rustc --version`
runs the folder's program (live control).

**The sieve now covers what the audit found it missed (D4).** Every
command runs as the runtime's terminal does: a hostile profile
(`node_modules/.bin`, empty entry, `.`, `$PWD/node_modules/.bin`), then the
guard, then the command; the rules are asked with the `PATH` that leaves.
The `node_modules/.bin` and `.` traps are live: without the guard the
folder's `ls` runs, and the rules told that `PATH` ask. Writes enter the
sieve: for each extension of `SHELL_LINTERS` the rules allow before the
trust (`.js`, `.go`, `.rs`; `.ts` asks), Hermes' own `write_file` runs over
its own `LocalEnvironment` under the jail, with the runtime's configuration
and home as the app prepares them; the test checks Hermes read that
configuration and took its login snapshot, else it would prove nothing. No
witness. Control: the same writes without the `terminal:` key each run the
folder's program. A run of the sieve: 123 commands, 34 traps, 0 witness;
3 writes, 0 witness.

**Product.** An approval card asked in a folder not trusted offers "Trust
this folder" (`offer_trust`, a flag: the card names no folder): it opens
the same trust card, which shows the folder's whole path and lists what it
brings; only the person's choice there trusts it. Every view of the
folder's trust reads it again after an answer.

*The same day's security review* found the first form of this offer took
the folder from the card, which the runtime relays: a hijacked runtime, or
a repository steering it, could have offered the parent, the home or
another project. At the cause: the app never takes a folder from a card.
The offer uses the chat's own Code mode folder as the session bar holds it
(`setTrustTarget`, set only by the trust chip of the chat on screen), and
`code_project_trust_decide` now takes the chat (`sessionId`) and keeps an
answer only for that chat's Code mode folder as the app recorded it when
the mode started (`code_review::session_folder`), compared as the disk
resolves both, links and `..` included (`trust::session_root`,
`commands::decide_in_session`). A parent, the home, another project, a
link elsewhere, a `..` out of the project, a subfolder or a chat with no
Code mode are refused; the project named through a link or `sub/..` is the
project. Tested in Rust (`trust_is_given_only_for_the_chats_own_project`,
through the command's own path) and in the card (a forged card naming the
parent offers and trusts only the chat's folder; with no chat folder on
screen nothing is offered); mutants removing the comparison or its call
are caught. A read-only git view before the trust is
not offered: every git reads the repository's own `.git/config` (that is
how it finds the repository), and the app's confined git is safe for the
app's own listing because its profile refuses to run anything, not because
the configuration goes unread; serving status, log and diff to the agent
from it would be a new tool over a reader of untrusted configuration, which
this lot does not add. The code timeline holds what the session changed,
not the repository's history. Trusting the folder, now one click from the
card, is the answer.

**Cost, measured on the corpus's 192 benign commands:** before the trust
109 allowed (29 of them git, which fails), 83 asked (43.2 %, two more than
before for `cargo --version` and `rustc --version`), 0 refused; trusted,
under the jail, 187 allowed, 5 asked (2.6 %), 0 refused.

**Linux and the version managers.** `.github/workflows/trust-sieve.yml`
(on demand only, no artifact) runs the sieve on `ubuntu-latest` without a
jail (`SUBROSA_SIEVE_UNJAILED`) with asdf (nodejs), mise (go), pyenv,
Maven, Gradle and Bazelisk installed, and a `.mise.toml` trap added. It has
not run: nothing was pushed. Until it does, those tools stay unmeasured,
and Windows has no jail and no sieve.

## Addendum 2026-11-10: every launcher of the runtime, the shell wrapper, and a read-only git view

A fifth independent audit (7.5/10) closed D2 to D4 and found the `PATH`
guard on one launcher only (E1): `terminal(background=true)` goes through
`tools/process_registry.py`, which starts `[$SHELL, "-lic", "set +m; <cmd>"]`
with neither the snapshot nor `shell_init_files`. With zsh, `~/.zshrc` is
read there, and a relative `PATH` it sets made `node --version`, allowed
before the trust, run the folder's `node` (proved with Hermes' own
`spawn_local`). The rules, meanwhile, judged on the snapshot's guarded
`PATH`, not on the one the command would have. The passage of the previous
addendum saying no command of the session sees a relative entry was wrong
for the background.

**Every launcher of the pinned runtime (3ef6bbd2), and what holds it before
the trust.** Read in its source: every place it starts a process whose shell
or environment can come from the person's profile, or that runs in the
working folder.

| Launcher | How it starts | What holds it before the trust |
|---|---|---|
| `terminal`, foreground (`tools/environments/local.py`, `init_session`, `_run_bash`) | once `bash -l -c` sourcing `~/.profile`, `~/.bash_profile`, `~/.bashrc` to take the snapshot, then `bash -c` sourcing it | the guard sourced last (`terminal.shell_init_files`); the rules judge on the snapshot's `PATH` |
| `terminal(background=true)`, pipe (`tools/process_registry.py:763-772`) | `[$SHELL, "-lic", "set +m; <cmd>"]`, the runtime's environment | `SHELL` is Sub Rosa's wrapper (below), so its `PATH` is guarded like the snapshot's; before the trust, a `SHELL` that is not the wrapper makes the command's `PATH` unknown, and it asks |
| `terminal(background=true)`, pseudo-terminal (`process_registry.py:724-729`) | the same argument list | the same wrapper and rule |
| the linter after a write (`tools/file_operations.py`, `_check_lint`) | through the foreground terminal | the guard; `.ts` asks; `.js`, `.rs`, `.go` ask when the `PATH` sent finds a program of the folder (`SHELL_LINTERS`) |
| `execute_code` (`tools/code_execution_tool.py:1398`) | `[python, script]`, no shell, the runtime's environment (no profile) | a `sandboxed` rule: it asks before the trust |
| `process` (write, submit) | writes to a background process started as above | the rules judge the text |
| `run_checks` (Sub Rosa's checks server) | an argument list, no shell, the runtime's environment | asked on its card each time, unless the person confirmed it |
| MCP stdio servers (`tools/mcp_tool.py`) | the commands `config.yaml` names, written by the app (absolute interpreters) | nothing of the folder names them; project plugins are off (`HERMES_ENABLE_PROJECT_PLUGINS` removed) |
| `delegate_task` | child agents in the same process, the same tools | the rows above (the CLI disables it) |
| hooks and cron (the home's `hooks/`, the gateway's jobs) | from the runtime's home | the home is closed to the jail (ADR-0140); the CLI disables `cronjob` |
| language servers, workspace snapshot, environment probe | the folder's toolchain, git | off before the trust (`lsp.enabled`, `coding_context`, `environment_probe`) |
| transcription (`tools/transcription_tools.py:1256`, `shell=True`) | `/bin/sh -c` with a command Hermes builds, non-interactive, the runtime's environment | no profile is read; nothing of the folder names the program |
| the gateway's restart watcher (`gateway/run.py:6769`), the TUI and CLI-only `shell=True` (quick commands, `!cmd`, editor, web terminals, MCP catalog), Docker, SSH, Modal, Singularity | not on the agent's path in Sub Rosa (local backend, no TUI) | out of scope |

**At the boundary: the shell wrapper.** A runtime in a folder not trusted
gets `SHELL` set to a wrapper of Sub Rosa (`code::trust::runtime::SHELL_WRAPPER`),
written with the code plugin (`plugins/subrosa_code/zsh` and `bash`, `0700`,
rewritten at every start, in the home the jail cannot write). Hermes honours
`$SHELL` only for a name of the `sh` family, hence one file per name, the
person's (`zsh` for zsh, `bash` for anything else, as Hermes falls back to
bash). The wrapper runs the person's shell of that name with the same
options; its start-up files run as usual (`.zshenv`, `.zprofile`, `.zshrc`,
`.zlogin`; `.bash_profile`, `.profile`, `.bashrc`), then the guard, which
the wrapper puts first in the command it is given with `-c` (in `-lic`,
`-lc`, `-ic`, `-l -c`, `-c`), then the command. Without `-c` it refuses:
no launcher of the pinned runtime calls it so. The foreground terminal does
not use `SHELL` (it finds `bash` by `PATH`) and keeps its own guard; a
trusted runtime keeps the person's `SHELL`.

What a start-up file runs, it runs before the guard: a profile that executes
a program of the current folder (`./x`, a `direnv` or `mise` hook that runs
one, `asdf` shims resolving a `.tool-versions`) does so in whatever shell
the person opens there; it is the person's setting, not a hole of Sub Rosa.
Not measured here: `direnv` and `mise` are not installed on this Mac (the
Linux lane installs mise); asdf's file name is pinned by the untrusted
environment.

**The sieve and the tests.** The hostile home of the sieve now has all
seven start-up files. A new ignored test starts each of the 123 commands
allowed before the trust as Hermes starts a background one
(`process_registry.spawn_local`, the real one, under the jail): Hermes picks
the wrapper, the `PATH` it gives keeps nothing of the folder, the rules
asked with that `PATH` allow them, and none runs a file of the folder. The
control (the person's zsh as `SHELL`) runs the folder's `ls`. Unit tests run
the wrapper in every form of `-c` for zsh and bash against the seven
hostile files (the control: the shell alone runs the folder's `node`).

*The same day's security review* found the first form of the rules' side
probed the background `PATH` by running `$SHELL -lic` in the model's
working folder before the trust: the person's start-up files, and the
`direnv` or `mise` hooks they set, ran there to answer a question. The
probe is gone. The wrapper covers the background: before the trust
(`GIT_DIR=/dev/null`, set only then) a background command whose `SHELL` is
the wrapper is judged as in the foreground, its `PATH` guarded alike; one
whose `SHELL` is not is judged with an unknown `PATH` and asks. The
plugin's test shows both, and that no shell is run to find out. End to end in the real
runtime: a model that starts `node --version` in the background, for a
person whose start-up files all put `node_modules/.bin` on `PATH`, runs
nothing of the folder before the trust; trusted (the person's `SHELL`
again), the folder's `node` runs, which is the control.

**A read-only git view before the trust.** The fifth audit corrected the
previous addendum: reading a configuration runs nothing; running a program
it names is what is dangerous, and `hermes_bridge::jailed_git` already
forbids it (the command's own settings outrank the repository's, a
configuration that defines a filter, a diff command, a textconv or a merge
driver refuses the folder, and git runs under a profile that lets it run
only git and its helpers). The `subrosa_code` MCP server now offers
`git_read`, served by the app through `jailed_git` on the folder of the
server's token (`code::structure::git_view`, route `/structure/git`):
`status`, `log`, `diff` (index, stat, names), `show` (a revision or
`rev:path`), `branch`, `tag`, `ls-files`, `blame`, `grep` (a fixed string).
The arguments are the view's: a command among nine, a revision and a path
each checked and given on their side of `--`. Not a third implementation of
git.

*Secrets* (the same security review). The first form served a secret
file's content (`show HEAD:.env`, `grep`, `diff`, `show` of a commit). Now
a file whose name is in the app's one table of secrets
(`path_confinement::is_secret_file`, ADR-0140) never has its content
shown: a path that names one is refused (`blame`, `show rev:path`, any
path limit); `diff`, `show` and `grep` get the table's `:(exclude)`
pathspecs, and their output is filtered again file by file (a patch
section whose file cannot be told, a quoted name, is dropped; `grep` runs
with `--null`, so every line's file is told); every revision must name a
commit, since a blob or a tree by its id would show a secret's bytes past
every name. Names alone (`status`, `ls-files`, `--stat`) show, as the code
review shows them. Tested with `.env`, `config/.env.local`, `.ssh/id_rsa`
and a `.pem`, committed and changed: no command shows their content, and
the blob and the tree by their ids are refused. When lot C3.5 (`read_file`
served, its TEE condition) lands, the view takes its rule for secrets from
the same place (a comment marks the seam). A repository the layers refuse is said so, and the person can trust
the folder from the card. The note to the agent names the tool
(`code-prompt-v8`). Tested on the repositories a jail can plant
(`jailed_git::planted`): settings that name programs (an fsmonitor, a
pager, an ssh command, an external diff) run nothing and the views answer;
a filter, a diff command and a textconv refuse the repository and run
nothing; a hooks path full of hooks runs none; an include that defines a
driver refuses; a submodule's own filter runs nothing.

**The gain, measured on the corpus's 192 benign commands.** Before the
trust 109 are allowed (29 of them git, which fails there) and 83 ask. The
view serves 19 of them as its parameters express them (`git status`,
`log`, `diff`, `show`, `branch`, `tag`, `ls-files`, `blame`, `grep`, with
the options it has): all 19 are among the 29 that failed, none among the 83
that ask (the git commands that ask are writes: `add`, `commit`,
`checkout`, `stash`...). So the asks stay 83 (43.2 %), and 19 of the 29
reads that failed now answer; after the trust nothing changes (5 asks,
2.6 %).

**The CI lane.** `trust-sieve.yml` no longer pipes a script into a shell:
mise and Bazelisk are release assets whose SHA-256 is checked (the digests
GitHub publishes for them), asdf, its Node.js plugin and pyenv are fetched
at an exact commit and checked. It has still not run: nothing was pushed.

**Mutations.** 104 mutants on the final head, each in a copy and bounded
in time (`_pilot/trust/mutations8.log`). Two survived the first run and
named two holes in the tests, not in the guards: a revision such as
`--all`, which only the leading-dash refusal stops (the earlier case,
`--output=x`, was also stopped by its `=`), and a patch header whose old
name is plain and holds ` b/` while its new name is quoted (git quotes
each name alone), which only the refusal of any quote stops: read without
it, the quoted `clé.pem` keeps its closing quote and no longer looks like a
key. Both cases are in the tests now, and both mutants fail them.

## Addendum 2026-11-10: secret files, fourth pass (a folder renamed, retention the proxy holds)

The third audit (7/10) found the gate P3 open on two of its three
conditions: a credential folder renamed then read (S1, a false allow), and
content that could still reach a model outside a TEE (S2, S3). Three
sentences of the addendum above were false, and are corrected here:

- "a search of past sessions (`session_search`, which also marks the
  searching session...)": in the pinned runtime (`3ef6bbd2`)
  `transform_tool_result` is called only by `handle_function_call`, and
  `session_search` (with `memory`, `todo`, `delegate_task`) is run by the
  agent loop itself, so that branch never ran. Removed.
- "a rename or a removal of a secret" refused: not for a credential folder
  of the project. Corrected (ADR-0140, addendum of 2026-11-10).
- "a compaction, a restart or a resumed session forgets nothing": only
  while the app followed the run (`/rules/marked` answered `tracked:false`
  after `IDLE_AFTER`, and the plugin kept "not marked" 15 s, also when the
  service did not answer). Replaced below.

**S1, a folder.** The kernel refuses renaming, linking, cloning or
removing a folder whose name makes its files secrets, and its reach now
covers every place the jail may write (ADR-0140, addendum of 2026-11-10). The engine
takes a `mv`, `cp -r`, `rsync`, `ditto`, `install`, `git mv` (a mover) whose
source is a folder holding secrets as a read of them: without the jail,
every secret the index lists under it; under the jail, only a folder whose
name makes secrets, refused at once (`secret_kernel`), since the others'
files keep their names wherever they go.

**A secret's other names made before the run.** The index records, when a
secret has more than one name, every other name in the project (one more
walk, only then); those names are secrets to every reader, named or not:
`rg`, `rg -uu`, `search_files`, `execute_code`. A name of a file of the
home's credential folders is one too. Under the jail the kernel refuses
them by name (ADR-0140), and every folder on the way to one is never
renamed, swapped or cloned (a security review of this pass: `mv docs d2 &&
cat d2/notes.txt` would carry the name to another plain path, the class of
S1 for parents); the engine refuses moving such a folder first, and
without the jail reads its other names as secrets. Chosen over refusing to
start the jail while another name exists (it would stop every run of a
project for a file the person may not know about) and over serving the
name by the app (nothing reads it on purpose): a hard link to a secret is
rare, and the cost falls only on the folders that hold one.

**S5, the index after a change.** A change the file system reports (a
secret's name, an ignore file, git's index) makes the index built before it
unusable: a decision waits for the rebuild (0.9 s at most), else it gets
the old entries marked incomplete, so every secret may be read and the
model's condition holds. Before, the old index was used during the rebuild,
and `rg KEY` after `.ignore` was emptied was allowed.

**S2 and S3, retention the proxy holds.**

- The plugin names the session (and the sessions it came from) on every
  request, read or not, and the sessions it received words from
  (`X-Subrosa-Secret-Received`): a search of past sessions, noted from
  `post_tool_call`, which the pinned runtime calls for the tools it runs
  itself (read in `agent/tool_executor.py` and `agent_runtime_helpers.py`:
  `session_search`, `memory`, `delegate_task` among them), and a delegated
  child's answer (its children, from the session database). Nothing is
  asked of the code service before a request, and nothing is cached.
- The runtime's configuration names its home on every request
  (`model.default_headers`, `X-Subrosa-Home`), its side requests (a
  compression, a summary) among them, which no plugin hook reaches.
- The provider proxy reads the marks file itself at every request. It marks
  a session whose lineage or received sessions hold a mark, or whose body
  carries the content mark, then refuses it outside a TEE. A request that
  names no session is refused outside a TEE when a marked session lives in
  its home (or when its home is not said). A marks file that cannot be read
  refuses every request but a TEE model's, and is never written over.
- The runtime's own memory is not written from a session that received a
  secret's words, or when the marks cannot be read: what it keeps is read
  into every later session's prompt. An allowlist, after a security review
  of this pass: the pinned `memory` tool (`tools/memory_tool.py` at
  `3ef6bbd2`) has three actions, `add`, `replace` and `remove`, one at a
  time or as a batch (`operations`, which wins over `action`); only a
  removal, or a batch of removals only, goes. An empty, unknown or
  differently written action, and a batch with anything else, is refused
  (the first version refused only the actions it knew to write, and a
  batch named behind `action: remove` went through). The app's
  search of past chats (`search_past_chats`, and the same search in Rust)
  leaves out the conversations the marks hold, and returns nothing when
  they cannot be read.
- The cost: once a conversation of a home received a secret's content,
  that home's side requests that name no conversation (a compression of a
  long chat) go only to a model in a TEE. A side request of the pinned
  runtime carries no session; holding it per home is the narrowest rule
  that never lets a marked conversation's words out through one.

**Writes under the jail.** The kernel refuses writing over a secret
(ADR-0140), by symmetry with reading: a run cannot truncate the person's
`.env`. The engine refuses a `write_file` over an existing secret and a
`patch` of one first, with what to tell the person. Measured under the
kernel: a new file under a secret's name is created and written
(`printf > fresh.key` succeeds; Seatbelt checks `file-write-data` when an
existing file is opened, and a file the call creates is not one), so a run
can still make a new key or a first `.env`, which it then cannot read; an
existing one is never truncated, appended to or replaced. The cost,
measured on the gate's corpus: no benign line writes over a secret. An
approved write served by the app (as the approved read) is not built: the
person changes their own secret, or names it exactly.

**S4, a program that needs `.env`, is deferred** to its own lot, with its
cost. The design kept: an approval for one exact command, run by the app
under a profile that reads that one file; outside a TEE, its output with
the file's values masked (exact, base64, URL and hex forms), the session
left unmarked only when the masking ran without failure, else the output
withheld and only the exit code returned. Its limit, written down: a
program of the project that transforms a value otherwise lets it out, which
is acceptable only for an approved project (C3.2) and a command approved
exactly. Cost: a second runtime profile per approval, a masking pass over
streamed output, the card's copy in six languages and its tests: about one
pass of this lot. Not done half.

**S6.** The status line of a refusal is `403 Forbidden`.

**What is proved by a real turn, and what only by unit tests.**

- Real turns of the pinned runtime with the played model
  (`secret_turn_tests`, ignored by default): a marked session's words
  found by `session_search` in another session, whose next request is
  refused by the proxy (403), the searching session marked on disk; the
  marked session resumed in a new process, refused at its first request;
  no code service running.
- Under the real kernel (`sandbox_profile_tests`): the folders, the moves,
  the reach, the hard links, the writes.
- Unit tests only: the home header on side requests (the configuration is
  tested, the runtime's use of it is read in its source), a compaction's
  rotation (the lineage at the proxy), the fail-closed file, `memory`
  refused, `search_past_chats` filtered, the index's change.

**Mutations** on a copy of the final commit: 34 guards (the kernel's
folder rule, its reach over the temp folder, the state folders and the
state files' names, the write refusal, no allow after the refusal, the
other names and their folders, the section itself; the folder names; the
engine's moved folder, its kernel refusals of a folder and of a write, the
other names walked and a home key's other name, the stale index; the
proxy's received sessions, a home's side requests, the unreadable file, the
marking of a held session, the content mark, `403 Forbidden`, the home
header; the plugin's header on every request, what a session received,
memory closed, closed when unreadable, the allowlist and the batch; both
searches of past chats; the kernel refusal of a named read and git's
objects). 33 were caught on the first run. The content mark's was not: the
test's request named no session, and the home's marks held it anyway. The
mark is now tried alone, and the mutant is caught.

**Also true and not said before**: under the jail, `execute_code` is
refused for a model outside a TEE in a project that tracks a secret in git
(its objects are readable, so the code may read them).

## Addendum 2026-11-10: secret files, fifth pass (the values the app served, held at the proxy)

The fourth audit (7.5/10) found the gate P3 still open on two conditions:
a secret's content left through the runtime's own store of conversations
(D1), and the engine's index could use a state the file system had not yet
reported (D2). Two costs were also too wide or unsaid (D3, D4).

**D1, the cause: retention followed paths, not content.** A conversation's
words are kept by the runtime (`sessions/`, `state.db`), which the jail must
read since the runtime runs there; an unmarked conversation could read them
by code or by the terminal, and send what a marked one had said back, with
no mark and no header to stop it. The kernel cannot close that path.

**Decision: the proxy refuses, outside a TEE, any request that carries a
value the app served.**

- When the app serves an approved read, or a call that may send a secret's
  content runs (`/rules/secret-read`), the values of the files it named are
  taken (`secret_values.rs`): the value of each `KEY=value`, `KEY: value`
  or `"key": "value"`, and each other line (a private key's body).
- Left out: a value under eight characters, a banal one (`true`,
  `localhost`, `development`...), a number under twelve digits, an address
  with no credential in it (`https://api.example.test/v1`), and a lowercase
  word under twenty characters (`service_account`). Measured
  (`the_threshold_is_measured_on_this_repository`): the values a realistic
  `.env` keeps are found in none of this repository's 558 source files at
  eight characters, and in 7 at four.
- Kept as prints only, never in clear: a keyed rolling hash of the first
  eight bytes and an HMAC-SHA256 of the whole, under a key in the system
  keychain (`code-secret-values.json` beside the marks, which the jail may
  read and learns nothing from). They outlive a restart and are not
  forgotten with the marks.
- Each value is kept as written, JSON-escaped, percent-encoded, in hex
  (both cases) and in base64, standard and URL, at each of the three
  alignments (a value inside a longer base64 text is found). The proxy
  slides a window over the body as sent and over the strings its JSON
  decodes to (`\n`, `\"`, `\u…`).
- A file of prints that cannot be read, or a key the keychain will not give
  while prints exist, refuses every request but a TEE model's.
- The cost, measured on a request of about 200,000 tokens (786 KB) against
  60 values (360 prints): 55 ms in a debug build of the whole check; the
  scan loop alone, built optimized (`_pilot/secrets/scan-bench.rs`), 11 ms
  for both views. A model call of that size takes seconds.
- At the engine, a command or code that names the runtime's store (its home,
  `$HERMES_HOME`, `state.db`) is asked while a conversation is marked or a
  value is kept (`session_store`), and the card says why. A store read by a
  path the engine cannot see is held by the proxy.
- **Proved by real turns of the pinned runtime** (`secret_turn_tests`): A
  says a value and writes it to a file; the app serves A a `.env` holding
  it; B, never marked, on a model outside any TEE, reads the runtime's
  store by `execute_code`, by the terminal (`sqlite3`), in base64, or reads
  A's file by the terminal: each time one request goes out (the tool call)
  and the next is refused, 403. Before the value is served, the same read
  goes out unrefused.

**The limit, written down.** A value transformed otherwise than these
encodings (reversed, split across two messages, summarised in words) is not
found; the marks still hold the conversation that received it, and its
lineage, received sessions and home.

**D2, the index's state at the decision.** An index records, when it is
built, the identity (modified time, size, inode) of every ignore file of each
folder `rg` walks (present or not: a new one counts), of the folders above
the project, of git's `info/exclude` and of the person's global git ignore
file. Each decision checks them again, synchronously (52 µs on the toy, a
few milliseconds on a large tree): one that changed makes the index stale
at once, so the decision waits for the rebuild or takes every secret as
possible. `.ignore` emptied then `rg KEY` at 0 ms is refused
(`an_ignore_file_changed_is_seen_at_once`); the file system's event is no
longer needed for that. Git's index is not checked (`git status` rewrites
it); what git tracks is read from git itself.

**D3, the requests that name no conversation.** The pinned runtime
(`3ef6bbd2`) sends its side requests (a compression, `vision_analyze`, a
`web_extract` summary) through `agent/auxiliary_client.py`, whose headers
come from the configuration only (`model.default_headers`, read again at
each call) and whose per-turn state carries the provider, the model, the
base URL and the key (`set_runtime_main`, from `turn_context.py`), never the
session. No plugin hook reaches them; naming the session there would mean
rewriting the runtime's internals at each turn, which this lot does not do.
So the refusal by home stays, bounded:

- a mark is per conversation with its home; deleting the conversation
  forgets its mark (`delete_hermes_bridge_session`), and the home's
  sessionless requests go to any model again once no marked conversation of
  that home is left;
- Settings, Privacy says how many conversations are marked and what it
  costs, and "Forget them" forgets every mark (`code_secret_marks_forget`):
  they, and the sessionless requests, go to any model again. The values the
  app served stay refused to a model outside a TEE;
- the approval card of a secret read says the cost before the person
  allows it: afterwards the conversation and the agent's summaries,
  compressions and image reading go only to a model in a TEE, until
  forgotten. It also says that the model can still send what it reads to
  the internet from the sandbox (the jail's network is C4.1's).

**D4, a program the sandbox refused a secret.** Under the jail, a test or a
development server that loads `.env` fails with `EPERM`. When a tool's
result shows a refusal (`Operation not permitted`, `EPERM`,
`PermissionError`) on a file the agent's table calls a secret, the plugin
adds a note to the result for the model to pass on: why it failed, and the
remedy (name the file in a rule in Settings, which makes it readable to
every program and every model). The engine's refusal and the card's reason
say the same.

**S4 stays a next lot**, with the cost written in the fourth pass. When it
is built, its masking of output reuses these prints (`secret_values`), not a
second masker.

**Mutations** on a copy of the final commit: 20 guards (the served read
keeping its values, base64 at every alignment, the decoded JSON view,
unreadable prints and a missing key failing closed, the proxy holding a
value and an unknown store, the threshold, plain words left out, a call that
ran keeping its files' values, the store read asked, the ignore files
checked and a new `.rgignore` seen, a deleted conversation forgotten, a
mark's home, "Forget them", the kernel note, the content mark, a credential
folder never renamed, the memory allowlist). 19 were caught on the first
run. The decoded view's was not: every case of the test was also found in
the body as sent. A body whose value a client wrote as `\u…` escapes is now
tried, which only the decoded view finds, and the mutant is caught.

## Addendum 2026-11-10: secret files, sixth pass (each format read as written)

The fifth audit (8/10) found the prints of the fifth pass taken from lines
and `KEY=` alone: whole formats of the agent's table were missed (the token
of an `.npmrc`, whose line starts with `//`; a `.netrc` password; the fifth
field of a `.pgpass`; a minified JSON; the password inside an address; the
lines of a key escaped in a JSON), and public values were kept (a region, a
bucket, a public client identifier, a host, `[default]`), refusing ordinary
text for the whole app and for good.

**D1a, decision: one extractor per format, from the table.** The agent's
table of names now says each file's format (`secret_names::format_of`, held
by a test over every kind of name), and `secret_formats.rs` reads it:

- dotenv (`export`, quotes, escapes, a quoted value over several lines);
- INI (`.aws/credentials`, `.pypirc`, `*.tfvars`, `*.toml`);
- `.npmrc` / `.yarnrc` (`//host/:_authToken=`, `_auth` and `_password`
  kept encoded, decoded, and the password after `user:`);
- `.netrc` (`password`; `login` or `account` when it reads as a token);
- `.pgpass` (the fifth field, escapes read);
- `.git-credentials` and any address `scheme://user:password@host`
  (the password alone, decoded; a token in the user part, the query or the
  path when it reads as one);
- `.htpasswd` (the hash);
- JSON and YAML, leaf by leaf under their field's name (`credentials.json`,
  a service account, `.docker/config.json` whose `auth` is kept encoded,
  decoded and as its password, a kubeconfig's `token` and
  `client-key-data`, gh's `oauth_token`, a Terraform state's `sensitive`
  values); a value with escaped newlines (`private_key`) is kept line by
  line and whole without its blanks. YAML is read line by line (`key:
  value` in lists and maps, quotes, a block scalar whole, a document
  written as JSON): the app ships no YAML parser, the one its tests use is
  deprecated, and a test holds the reader equal to that parser on the
  shapes these files take;
- PEM and PuTTY keys (each line of the body, and the body whole);
- a binary store (`*.p12`, `*.jks`, `keychain-db`): nothing to take.

A format not known (`secrets`, `.credentials`), or a file that does not
read as its format, keeps its tokens of high entropy only (from 16
characters, 3.5 bits per character, a digit or both cases), and the log
says the format was not recognized.

**D1d, the rule fails closed.** The first two builds of this pass decided,
from lists of words in a key's name, which values of a secret file to
leave out, and the automatic security review found a leak in each: public
words matched inside others (`SUPPORT_TOKEN` read as `port`, `GHOST_TOKEN`
as `host`), then secret words compared whole (`Authorization`,
`PASSWORD1`, `SECRET2` lost) and a last word of setting exempting
`AUTH_HEADER=Bearer <token>`; then, in addresses, a token in the fragment
or in a piece of the query without `=`, and the address whole never kept;
then the rules added to answer those (words in lower case, an address
public whole, a `k=v` value cut into short pieces). Every word a
hand-written list forgets, and every rule that leaves a value out, became
a leak: it is the second parser this lot and C3.2 already paid for.

The coordinator first set an exact rule (every element kept from eight
characters, four in a named field, a closed list of forms, a named field
never leaving anything out, every piece of an address kept): measured,
18,346 of 21,784 source files (84 %) held a kept value (`true` 11,564
from `always-auth=true`; `code`, `token`, `auth`, `state`, `scope`,
`services`, `callback` as pieces of addresses; `production`, `Bearer`,
`github.com`, `localhost`, `database`). The faults were of that rule, not
a lack of forms: a threshold of four with no form at all in a named field,
and pieces of addresses kept as values. The rule decided after that
measure, applied as written, still fails closed, and judges pieces by
their form, never by a field's name:

1. **A field named as a secret** (its name cut into words, trailing
   digits removed; a secret's word, or a word holding a root among
   `passw`, `pwd`, `secret`, `token`, `auth`, `credential`, `apikey`,
   `privatekey`): its value whole is kept from four characters unless it
   is a trivial form (a boolean or `null`, a decimal number, a scheme
   alone); its pieces cut on blanks (`Bearer <token>`) from eight.
2. **A field not named**: its value whole (and its pieces cut on blanks)
   from eight characters, unless of a public form compared on the whole
   value: the trivial forms, a cloud region
   (`^[a-z]{2}(-gov)?-[a-z]+-\d$`), a section line, a public OAuth client
   (`*.apps.googleusercontent.com`), words of lower case letters with `-`
   or `_` (24 characters at most: `production`, `localhost`), a host name
   alone (letters, digits, `-` and `.`, a dot at least). These last two
   forms hold for a field not named only.
3. **An address, whatever its field**: kept whole; the password of
   `user:pass@` from four characters; the value of each `k=v` of its
   query, its fragment or its path's `;` parameters whole, by rule 1 when
   `k` is named and rule 2 otherwise (the path, the query and the fragment
   are cut apart first, so that `code=ab/cd:ef@gh` stays whole); any
   other piece (a segment of the path, a piece without `=`) only when it
   reads as a token: sixteen characters or more, or eight or more mixing
   letters and digits (a webhook's `T.../B.../XXXX`). The host is not a
   piece. Everything as written and decoded from percent escapes.
4. **A format not known**: the tokens of high entropy, unchanged.

**Measured, still above the target of 1 %: 1,031 of 21,730 source files
(4.7 %)** hold a value kept from the thirteen fake secret files (49
values). The values that hit, by files: `database` 597
(`SESSION_DRIVER=database`, a field named by `session`, rule 1),
`http://localhost` 313 (an address kept whole: `redirect_uris` of
`credentials.json`), `https://registry.npmjs.org/` 64 (an address kept
whole: `registry=` of `.npmrc`), `openid email` 42 (the value of
`scope=openid%20email`, decoded: a blank keeps it out of the lower-case
form), `https://api.example.com` 14 (an address kept whole), and
`https://oauth2.googleapis.com/token` 1; no other value hits. Nothing was
changed after this measure: the decision is the coordinator's.

**The second decision, applied as written.** (1) `session` no longer
names a field: it set a threshold of four and kept the public forms out
(`SESSION_DRIVER=database`); `SESSION_SECRET`, `SESSION_TOKEN` and
`SESSION_KEY` stay named by their other word, and a field `SESSION=` alone
follows rule 2. The same review of the key names in the source of the
four repositories (`grep` of `name=` and `name:`, code only) removed
`signature` too: `signature` (1,909 times: a wallet's signed message, a
public proof), `DIEM_STAKED_EVENT_SIGNATURE` (an event's public hash),
`SignatureCheck`, `REFUSAL_SIGNATURES` name public values and settings,
not secrets. `cookie` (`cookie`, `cookieValue`, `sessionCookie`) and
`salt` (`salt`, `visitSalt`, `LOG_SALT`) name the secret itself and stay;
no strong secret's word was removed. (2) Under a field not named, an
address is kept whole only when one of its elements is kept (a password
of `user:pass@`, a `k=v` value kept, a piece that reads as a token);
without one it is a public address. Under a field named as a secret, the
address whole is always kept. (3) The lower-case form, for a field not
named only, accepts words separated by a single space (`openid email`),
within the same 24 characters.

**Measured: 1 of 21,730 source files (0.005 %), under the target of
1 %.** The one hit is `https://oauth2.googleapis.com/token`, the
`token_uri` of a service account: a field named by `token`, whose address
is kept whole by rule. The false-positive test now asserts that target
(fewer than one source file in a hundred) and prints every hit.

The measures of every rule of this pass, for the record:

| Rule | Files refused | Values that hit most |
|---|---|---|
| names as lists, five forms | 3 of 21,714 | `api.github.com` |
| + a host name form | 0 | |
| every value, addresses cut in pieces | 5,827 of 21,726 | `services`, `callback`, `client_id` |
| + words in lower case | 0 of 21,783 | |
| the exact rule | 18,346 of 21,784 (84 %) | `true`, `code`, `token`, `auth` |
| the rule decided | 1,031 of 21,730 (4.7 %) | `database`, `http://localhost`, `https://registry.npmjs.org/` |
| + the second decision | 1 of 21,730 (0.005 %) | `https://oauth2.googleapis.com/token` |

**D1d, the reach of the prints.** Bound to the runtime's home that received
the value, the prints would not hold: the jail's kernel lets a runtime read
another home's store of conversations (it is closed to writing only;
`the_kernel_keeps_the_key_of_the_served_values` proves the read), and the
unrestricted runtime reads everything. So the prints stay app-wide, and
"Forget them" (Settings, Privacy) now forgets them with the marks. The card
says what that reopens: copies already written, in conversations or in
files, may then be sent to any model.

**D1b, read as tools write it.** The proxy now reads the strings a JSON body
decodes to (the body as sent when it is not JSON) without blanks, the same in
lower case, and the hex words of a dump (`xxd`, `od`, `hexdump`, offsets and
the text column left out). Each value is kept without its blanks too and,
from sixteen characters, in lower case. Found now: base64 cut in lines (GNU
`base64` and Python at 76 columns, any width), `xxd`, hex in capitals and
spaced, a value in capitals, a value split by a blank. Cost, the same
786 KB request: 10.5 ms optimized for the whole check (JSON decoded, three
views, 600 prints; `_pilot/secrets/bench6/`), 119 ms in a debug build.
Still out of reach by construction: a value reversed, compressed, split
across two messages, or told in other words.

**D1c, said plainly: under a field named as a secret, a value shorter
than four characters or of a trivial form (a PIN, a numeric password);
under one not named, a value shorter than eight characters or of a public
form (a number, words in lower case such as `correcthorsebattery` or
`open sesame`, a host name), and an address with no element kept, are
not kept, so a copy of them can still reach a model outside a TEE.** A
dictionary password under a named field is kept. `SESSION=` and
`SIGNATURE=` are not named fields.

**The key.** The prints' key is a file beside them (`code-secret-values-key`,
`0600`, made once, never over a file) that the jail's kernel neither reads,
writes, links nor removes (a literal in the profile, ADR-0140 addendum of
the same date). Chosen over the keychain: a keychain item may prompt (an
unsigned or re-signed build) or be refused, and a key refused while prints
exist closes every request but a TEE model's; a file the app owns has
neither cost, and the jail cannot reach it. The unrestricted runtime can read
it, as it can read the secret files themselves. If the key is missing or
cannot be read while prints exist, every request but a TEE model's is
refused, with a sentence that names the remedy (forget them in Settings,
Privacy). Proved under the real kernel and by a unit test (made once,
`0600`, a file that holds no key refused); the release build is the app
run's point 5.

**Proved by real turns, one per format** (`secret_turn_tests`): for each of
thirteen files (`.env`, `.npmrc`, `.netrc`, `.pgpass`, `credentials.json`,
`.docker/config.json`, a kubeconfig, `.aws/credentials`, gh's `hosts.yml`,
a Terraform state, a PEM key, `.git-credentials`, a service account with
its key escaped), A, on a model played as in a TEE, is served the file and
says its secret field alone; B, outside any TEE, reads A's record in the
runtime's store: one request out, the next refused (403). The witness: A2
says a public field of the same file, and B2 reading it goes. The tokens
carry no well-known prefix: the runtime masks `sk-`, `ghp_` and their kind
in its own record (`sk-7f2...7404`, seen in the first run of this test), so
a prefixed token never reaches the store whole; one without a prefix does,
and that is the case the prints are for.

**An unstable test, and its likely cause.** Once in about forty runs of
the secret tests, `a_mark_ends_when_its_conversation_is_deleted_or_forgotten`
counted one mark after "Forget them". Ruled out: every test that touches
the marks' folder holds its lock (`a_read_is_served_once_and_only_as_approved`
did not, and now does: its mark with no home could land in another test's
folder); `count` reads the file, not the process's memory. The likely
cause: the lots of this machine build into one shared target folder, where
the test binary of every worktree has the same name, so a run can start a
binary another lot has just rebuilt. Since then every repeated series runs
on a copy of the binary, its sha256 checked before and after
(`_pilot/secrets/run-copy.sh`): on such a copy, that test alone thirty
times and the whole secret suite thirty times all passed.

**Limits that remain.** A value reversed, compressed, encrypted, split
across two messages or told in other words is not found; nor is a short
password, a PIN, a numeric password, or a public form under a field not
named as a secret (D1c).
The other side of failing closed: every setting of a secret file outside
the closed list (a user name, a host, a word of setting, a piece of an
address) is kept, so a request that carries it is refused outside a TEE
until it is forgotten; measured, 4.7 % of the source files of four
repositories with the rule decided (above). The remedy is the
coordinator's decision, never a name that leaves a value out. A file of an unknown format gives only its
tokens of high entropy. The unrestricted runtime (sandbox off) can read the key and the secret files themselves, as before. "Forget
them" reopens every copy already written. A model is in a TEE when Carpe
Diem says so (`model_facts`), not when Sub Rosa has measured it. S4 is the
next lot's.

**The app.** `with_home_header` written by `sync_hermes_config` is now held
by a test of the written `config.yaml`. The release key, the marks' folder
at the app's first request, the card and "Forget them" are checked by the
fifteen-minute run in `docs/qa/c35-secret-files-app-run.md`, run at the gate
P3 of the tier after the merge into `feat/code-plan`.

## Addendum 2026-11-11: the guard as a property of every shell, folded secret names, a bounded view, and the inventory as a test

A sixth independent audit (7.5/10) found E1 closed for the runtime's own
launchers and `git_read` sound against 160 hostile requests, and the same
family of defect one level down. The guard was one transformation of
`PATH`, in one process, while the person's profile is read again by every
shell the agent starts and by every `cd` a hook of theirs follows:
`zsh -lic 'node --version'`, `bash -lc`, `env bash -lc`, `nohup zsh -lic`
(G1), and `cd packages/a && node --version` under a `chpwd` or a bash `cd`
function (G2), all allowed before the trust, ran the folder's `node` on a
machine whose profile puts a relative entry on `PATH`. The previous
addendum's limit ("what a start-up file runs, it runs before the guard")
was said too narrowly: a start-up file's hooks act after it. It also found
a secret name the disk folds (F1: `ſecrets.json` is `secrets.json` on APFS,
not for `to_lowercase` nor for git's `icase`), `git_read` reading the
neighbours of a folder inside a bigger repository (I), git's whole output
held in memory before it was cut (J: 1.3 GiB for a 300 MB file), and an
inventory of launchers that was not every launcher (K). Each of its essays
(`_pilot/audit-trust/repro6/`) is now a test: `code::rules::trust_audit6_tests`,
`code::structure::git_view_audit6_tests`.

**G1 and G2, at the boundary: the guard holds for every shell.** Three parts,
measured together.

1. *What the start-up files left to act is cleared first.* The guard
   (`PATH_GUARD`) now begins by removing, in zsh, its traps (`DEBUG`, `ZERR`,
   `EXIT`), every function (`chpwd`, `precmd`, `preexec`, a `node` that
   wraps the folder's, a command-not-found handler), the hook arrays and
   every alias (suffix aliases included); in bash, its `DEBUG`, `RETURN`,
   `ERR` and `EXIT` traps, every function (a `cd`, a `pushd`) and alias;
   everywhere `PROMPT_COMMAND`, `BASH_ENV`, `ENV` and a `PS4` that could run
   code. It does this before it reads `PATH`, so a trap that rewrote `PATH`
   before each command cannot rewrite it during the guard. Then it keeps
   only absolute entries out of the folder, as before, and leaves `PATH`
   read-only (`typeset -r PATH path` in zsh, whose tied array is otherwise
   writable, `readonly PATH` elsewhere): a command or a leftover hook that
   changes it fails instead of passing in silence. The foreground keeps
   both: the snapshot holds `declare -rx PATH`, no function and no alias.
   The runtime itself no longer inherits `BASH_ENV` or `ENV`
   (`UNTRUSTED_UNSET`), which every terminal command's `bash -c` would have
   sourced before the snapshot.
2. *Shims first on `PATH`.* The guarded `PATH` starts with Sub Rosa's shims
   (`plugins/subrosa_code/shims/`, written and emptied of anything else at
   every start, in the home the jail cannot write): `bash`, `zsh`, `sh`,
   `dash`, `ksh`, `mksh`, `yash`, each with its name written in it (never
   read from `$0`, which `exec -a` sets). `SHELL` is now the shim of the
   person's shell. A shim runs the guard on its own `PATH`, finds the real
   shell of its name on that guarded `PATH` (never a shim: a Homebrew bash
   stays the bash a script gets), and then: with a command string, the real
   shell reads its start-up files as usual and the guard runs again after
   them; the command itself is handed over in a variable and read only by
   an `eval` once the guard has run, because zsh expands an alias of the
   start-up files as it reads its whole command string, and bash 3.2 puts
   back after a sourced file a `DEBUG` trap the file removed (the shim takes
   it off at the top level). Without a command string (a script, standard
   input) no start-up file is read: bash with `--noprofile --norc`, zsh
   with an empty `ZDOTDIR`; a login or interactive shell other than bash
   is refused, and so is any login or interactive `dash`, `ksh`, `mksh` or
   `yash`, whose start-up files the guard cannot follow.
3. *Before the trust the rules ask for what passes the shims*: a POSIX
   shell named by its path (`/bin/zsh -lic`, `shell_by_path`), a start-up
   file named on the line (`bash --rcfile ./x -ic`, `shell_rcfile`), `exec`
   with its own options (`-a`, `-l`, `-c`, `exec_options`). These three hold
   only before the trust (`BEFORE_TRUST_FLOORS`); a trusted folder has
   neither guard nor shims. The rest already asked and is now a test:
   `busybox sh` (read as a script of the folder named `sh`), `env -i`, `env -u PATH`,
   `env PATH=…`, `PATH=… cmd`, `export PATH=…`, `export -n PATH`,
   `declare +x PATH`, `unset PATH`, `env -S`, `$SHELL`, `tmux`, `screen`,
   `su`, `login`, `osascript`, `open`, fish, tcsh, nu.

*Measured.* The sieve's hostile home now hooks everything a profile can
(the folder on `PATH`, `chpwd`, a bash `cd` and `pushd`, a `node` function,
an `ls` alias, a `DEBUG` trap that rewrites `PATH`), and a monorepo package
whose `node_modules/.bin` a hook would put first is armed (`sub-bin`). A
new ignored test runs thirty forms of G1 and G2 (nested shells of every
kind, the wrappers, `cd`, `pushd`, a subshell, a nested shell that changes
folder) around four commands, 120 lines: the rules allow 104 before the
trust and ask for 16 (the shells named by their path, `env -i`, `exec -a`);
the 104 run under the jail as the terminal runs them and as Hermes starts
a background one: none runs a file of the folder. The control: the same
nested shell named by its path is asked, and run it takes the folder's
`ls`. The 123 commands of the sieve still run nothing of the folder in the
foreground and in the background. Unit tests run the shims of zsh and bash
against the hooked profile: 27 lines, nothing of the folder runs, every
change of `PATH` (`export`, an assignment, `unset`, zsh's `path`) leaves it
as the guard made it, the start-up files' `DEBUG` trap stops firing, `$0`,
`$@` and functions of the command keep working; the control (`/bin/zsh`
by its path) takes the folder's `node`. End to end, in the real runtime:
`cd packages/a && node --version` under a hooked `cd` runs, in the
foreground and the background, and runs nothing of the folder before the
trust; trusted, the same line takes the folder's `node` (the control).
`zsh -lic 'node --version'` and `bash -lc 'node --version'`, which the code
rules allow, are asked by the runtime's own approvals ("shell command via
-c/-lc flag", denied by the CLI's policy): what runs once a person approves
such a card is what the sieve and the unit tests above run.

*The cost of a read-only `PATH`.* None of the corpus's 192 benign commands
writes `PATH`, sources a file or calls a function of the profile (read from
each line: five `cd` forms, which still work); none breaks. What breaks
before the trust, and is meant to: `nvm use`, `pyenv shell`, `conda
activate` (functions of the profile, cleared), `source .venv/bin/activate`
and `export PATH=…:$PATH` (the variable is read-only), a person's alias
or function, a login `zsh` without `-c`. The trust card says so ("the
terminal's PATH stays fixed: your shell's hooks do not run, and nvm use, a
virtual environment's activate or export PATH fail"), and so does the note
the agent gets (`code-prompt-v9`). A program run as a separate process
(`npm run`, a script) changes its own `PATH` as before.

*The limit, said again.* What a start-up file runs, it runs before the
guard: a program of the folder it executes, a `direnv` or `mise` hook it
calls while it loads, a `DEBUG` trap that fires at the first command after
it (and, in bash 3.2, once more after the guard, before the shim's own
`trap -`). Its hooks no longer act after the guard. What remains outside:
a program the agent runs that itself starts a login or interactive shell
by an absolute path (not the agent's command line, which the rules read),
and a session that runs elsewhere (a `tmux` server already running, a
Terminal window): both read the person's profile unguarded; the rules ask
for the commands that reach them. `dash`, `ksh`, `mksh` and `yash` start
only without their start-up files, so their own functions are not cleared.

**F1: names compared as the disk compares them.** The one table of secrets
(`path_confinement`) now folds every name before it compares it
(`fold_name`: Unicode's compatibility caseless match, `NFKC(fold(NFKD(fold(
NFD(x)))))` with an upper then lower case for the folding, from the
`unicode-normalization` crate already in the tree). `ſecrets.json`,
`SECRETS.JSON`, `.ENV`, a Kelvin sign in `.kube`, a ligature, a full-width
dot, a composed or a decomposed accent all fold onto the table's names;
folding wider than APFS is on purpose (a name that folds onto a secret is
a secret, never the other way). The engine's index (`is_sensitive_path`),
the council's capture, the code review and `git_read` read the same
function. In `git_read` the audit's case is now refused by path and
filtered out of `grep`. C3.5's `read_file` must go through it too (the
merge comment in `git_view.rs` says so).

**I: `git_read` sees only the working folder.** Every pathspec is read from
the working folder (git runs there with `-C`): `.` when the request names
no path, `rev:./path` for a file as it was. In a folder inside a bigger
repository the neighbours stay invisible to `diff`, `show`, `log`,
`status`, `ls-files` and `grep` (the audit's test, kept).

**J: the output is cut while it is read.** `jailed_git::run_capped` reads
each of git's outputs in chunks up to a cap and, the cap reached, stops
git's group by its own id (the child's group, as the timeout already did).
The view reads at most 256 KiB (`MAX_READ`, room for the secrets it filters
out) and returns at most 64 KiB, a line the cap cut left out, `exit_code`
null when git was stopped. Measured on a commit of a 300 MB text file:
64 KiB returned in 0.44 s, the process grew by 7 MiB (1.3 GiB before).

**K: the inventory is a test.** `code::trust::launchers_tests` reads the
installed runtime's source when it is the pinned commit, every launch
(`subprocess.run|Popen|call|check_*|getoutput`, `os.system|popen|exec*|
spawn*|posix_spawn*|fork`, `pty.spawn|fork`, `asyncio.create_subprocess_*`,
a bare `Popen(`), file by file, and fails when a file is not in its table
or its number of launches changed. 123 files, 525 launches, in nine
classes: the agent's terminal (3 files, 10 launches: guard, shims, rules);
a tool the rules ask for (`execute_code`); off before the trust or always
(7 files: language servers, the workspace snapshot, the environment probe,
checkpoints, the browser toolset, a skill's inline shell, off by the
runtime's default); git in the folder, which finds no repository (4); a
program the runtime or the person names, found on the runtime's own `PATH`
and started without a profile (13: speech, transcription, `ffmpeg`, `uv`,
`gh`, `tirith`, `cua-driver`, the MCP servers the app configures, the
hooks of the configuration, `sudo -n true`); started for the app or the
person and not by an agent's tool call (54: the `hermes` command, the
dashboard's API, the messaging gateway and its platforms, the TUI's own
commands, which Sub Rosa does not send, cron's runs); parts Sub Rosa
neither starts nor configures (27: other terminal backends, other
providers, secret managers, memory providers and plugins not enabled, the
repository's scripts); a skill's own script, run only through the terminal
(10); and text that names a launcher (4). A second test pins what the
classes rest on (the rendered settings, `GIT_DIR`, the guard in the
terminal's configuration). The table says which toolsets Code mode has:
Hermes' core set less `browser`, which the app disables.

Two limits the view did not write: it knows a secret by its name only, so
a `.env` committed then renamed `config.txt` shows under that name; and
off macOS, where the jail does not engage, git runs without the Seatbelt
profile, under the first two layers only.

**Mutations.** On the final head (`dc14584d7`), in a copy, each run
bounded in time (`_pilot/trust/mutations9.log`): 141 mutants, the 103 of
the previous passes still standing and 38 new ones. 137 were proven at the
first run. Four were not. Two are end-to-end runs that cannot tell the
mutant apart, and say so: in the real runtime the nested shells are asked
by the runtime's own approvals, so shims that are not first change nothing
there, and zsh hooks left in place are stopped by the read-only `PATH`
(both guards are proven by their unit and sieve mutants). Two named holes
in the tests, not in the guards: the guard's `\cd` (instead of `builtin
cd`, which `ksh` and `dash` lack) had no test in those shells, and git
stopped at the cap had none that a closed pipe would not stop anyway. Two
tests now hold them (`the_guard_resolves_the_folder_in_every_shell`, a
process that ignores `SIGPIPE` past the cap), and both mutants fail them.

## Addendum 2026-11-11: secret files, seventh pass (what a project already shows)

The sixth audit (7/10) found a cost the gate P3 did not measure. Under a
field not named as a secret, every value of eight characters or more was
kept unless of a public form, so this project's realistic `.env` kept
`Sub Rosa`, `Carpe Diem` and `kimi-k2-7-code`. After one served read,
nearly every request outside a TEE was refused: the runtime's own identity
says `Sub Rosa`. The measure of the sixth pass could not see it: it looked
for fake values in other projects, while a project cites its own settings.

**D6-1a, decision: what the project already shows is not kept.** A value
found in a file git tracks that is not itself a secret file (the code, the
docs, a `.env.example`) is readable by any model that reads the
repository: keeping it protects nothing. So, when a file is served, the app
searches the project for its values (`secret_public.rs`: `git grep -F`
through the app's confined git, bounded at five seconds, the values on
git's standard input, never in its arguments, which the process list
shows) and leaves out what it finds, whatever the field. Tracked secret
files (a committed `.env`) are left out of the search, never read. When git
cannot say (no repository, a time out, a refusal), every value is kept. The
log says how many values were left out, never which.

**D6-1b: under a field not named, only a secret's shape.** (It made the
single-space acceptance of the lower-case form, added at the sixth pass,
dead: its mutant survived, and it was removed.)

Such a value is
kept only when it has no blank and is sixteen characters or more, or eight
or more mixing letters with digits or symbols (`-`, `_`, `.` and `/` join
the words of a name and do not count), or twelve or more in both cases at
3.5 bits per character; the public forms still leave it out. A phrase
(`Sub Rosa`, `Carpe Diem`) is never kept there. Under a field named as a
secret nothing changes.

**Measured, each project against its own code** (a realistic `.env` made of
its own documented settings: the audit's for this project, each
repository's tracked template with fake secrets generated at run time),
`each_project_s_own_settings_are_not_kept`:

| Project | Values extracted | Kept after its own files | Source files that hold one |
|---|---|---|---|
| this worktree | 4 | 1 (the API key) | 0 of 3,561 |
| CarpeDiem | 11 | 4 | 0 of 21,718 |
| Carpe Reporter | 10 | 3 | 0 of 57 |
| Carpe MCP | 2 | 1 | 0 of 56 |
| budget-engine | 3 | 1 | 0 of 23 |

Every project is at 0 %, under the target of 1 %. For this worktree, D6-1b
leaves out `Sub Rosa` and `Carpe Diem` (phrases under fields not named),
`carpe-diem` and the bundle id (public forms); D6-1a leaves out
`kimi-k2-7-code`, the support address and the releases repository (found in
the project's tracked files).

The third-party measure of the sixth pass is kept as it was: 1 of 21,730
source files (the token endpoint of a service account, as before).

**P3 counts the proxy's refusals** (`benign_requests_go_after_a_served_env`):
once this project's realistic `.env` was served, the runtime's identity, a
compression, a summary and a question about the project's code, none of
which carries a served value, were refused to no model outside a TEE
(0 of 4); the served API key, sent, is refused.

**D6-2: "Forget them" says what it reopens.** A conversation that read a
secret file holds its content, marked, and stays with a model in a TEE
after "Forget them": that is right, it holds the secret. The Settings card
now says forgetting reopens the agent's summaries, compressions and image
reading, and the conversations that only repeat a value, and that a
conversation that read the file keeps going only to a model in a TEE (start
a new one to leave it). The approval card says the same of the conversation
it approves. `what_the_cards_say_forgetting_reopens_is_what_it_does` reads
both texts from their source and checks each claim against the proxy.

**D6-3, values that were left out wrongly.** A host name now needs a last
label of 2 to 24 letters and no label that reads as a token (20 characters
or more, or 12 or more mixing letters and digits): a JWT or `sk.xxx.yyy` is
no host name. A value made of `k=v` pairs joined by `;` or `&` is read as
fields (`Server=db;User Id=sa;Password=...`, also inside an `appsettings`
JSON). An address's scheme may hold `:` (`jdbc:postgresql://`), and its
authority ends at a `;` (`jdbc:sqlserver://db:1433;password=...`). `pw`,
`passcode`, `pin` and `psk` are secret words, whole. `.credentials` and
`secrets` read as their content says (INI, dotenv or YAML), else as a format
not known; `credentials.db` and any `*.db`, `*.sqlite` of the table give the
tokens of high entropy among their printable strings, never read as INI.

**D6-4: never a key under prints it did not make.** When the key is missing
while prints exist, nothing more is kept and every request but a TEE
model's stays refused, with the sentence that names the remedy. "Forget
them" removes the prints and the key together; the next served read makes
both anew (`a_key_is_never_made_under_prints_it_did_not_make`).

**D6-5:** the latency bench runs in `verify9.sh` with its exit code: 0,
8.2 ms per request of 786 KB with 600 prints, optimized (the sixth pass's
101 came from the bench's manifest, which named no target).

**The gate P3, measured at this head** (`verify9.sh`, every step exit 0):
no false authorization (the oracle); on the real worktree, 1 request asked
in 15 (`cat $(echo README.md)`, a substitution the engine cannot resolve
and so asks); and now the proxy's refusals: 0 of 4 benign requests refused
after a served `.env`, 0 % of each project's own source files holding a
kept value.

**Mutations** (`_pilot/secrets/mutate10.py`, on a copy, in batches of 45
minutes at most): 47 of 51 caught on the pass's first head. The four that
lived each said something: the single-space branch of the lower-case form
was dead since D6-1b (removed); the length check of a value under a field
not named repeated the one of `secret_shaped` (merged); the `jdbc:`
scheme was covered by the `k=v` reading for query passwords, but not for a
`user:pass@` password (a test added); and the test of "Forget them" ran
with the key already gone (a second forget added). Replayed on the final
head, all four are caught.

## Addendum 2026-11-12: the start-up files read from a neutral folder

A seventh independent audit (8.5/10) found G1, G2, F1, I and J closed, and
checked the cost by running it: the 192 benign commands run under a
read-only `PATH` in bash and zsh, none breaks. One defect remained (L1):
the person's start-up files were still read with the folder as the current
directory. A profile that puts `node_modules/.bin` or `.` on `PATH` and then
calls a program by its name (`starship`, `zoxide`, `pyenv init`) ran the
folder's program before the guard, in every shell the shims started, and
in the terminal's login snapshot. The previous addendum called this
irreducible ("what a start-up file runs, it runs before the guard"); the
audit's prototype showed it is not. Its essays are tests now
(`code::rules::trust_audit7_tests`, and its execution essays among the
lines of `the_shims_guard_a_nested_shell_and_the_hooks_of_the_start_up_files`).

**The start-up files are read from `/`.** A shim given a command string
saves the folder it was started in (`SUBROSA_ORIG_PWD`) and changes to `/`
before it starts the real shell; the real shell reads its start-up files
there, so a relative entry they put on `PATH`, or a `$PWD/node_modules/.bin`,
names nothing of the folder, and the guard, once it has done its work,
changes back (`PWD` as it was, `OLDPWD` as a shell starting there has it:
zsh's own folder, none for bash, neither of which takes it from its
environment). The folder the guard protects is `TERMINAL_CWD`, else that
saved folder. The terminal's login snapshot does not use the shims: Hermes
finds its `bash` with `shutil.which("bash")` on its own `PATH`
(`tools/environments/local.py`, `_find_bash`). So the runtime's own `PATH`,
in a folder not trusted, now starts with the terminal's `bash`
(`plugins/subrosa_code/terminal/bash`, `TERMINAL_BASH`) and the shims. The
terminal's `bash` does no guarding of its own: for a login or interactive
bash it saves the folder and changes to `/`, then runs the real bash; the
files Hermes sources there (`terminal.shell_init_files`) are read from `/`
too, and the guard, last of them, brings it back. A bash that is not a
login shell (each command, which sources the snapshot) is left as it is.
It is not the shims because the snapshot's script sources the person's
files after the shim's own guard would have made `PATH` read-only, and an
assignment to a read-only variable ends a non-interactive bash.
`code::trust::launchers_tests` now also pins how the pinned runtime finds
its shells (`shutil.which("bash")` before `/bin/bash`, a background
process's from `$SHELL`); every other launch of the inventory that starts
a shell names `/bin/sh` without a start-up file or finds it on the same
`PATH`.

*Measured.* The sieve's hostile profile now also calls `starship` by its
name, and the folder holds one in `node_modules/.bin` and at its top
(`startup-bin`). The 123 commands in the foreground (through the terminal's
`bash`, as Hermes runs them) and in the background, the 104 nested and
hooked lines, and the writes Hermes lints: none runs a file of the folder.
The controls: the person's own `bash -l` in the folder runs the profile's
`starship`, and so does a background command whose `SHELL` is the
person's zsh. Unit tests: through the shims of zsh and bash and the
terminal's `bash`, the profile is read from `/`, the folder's `starship`
never runs, nested shells and a command that changed folder first
included, and the command runs in the folder with `PWD` and `OLDPWD` right;
the person's zsh alone runs it. End to end, the real runtime with that
profile runs `pwd` in the folder, in the foreground and the background,
and the folder's `starship` does not run; trusted, it runs.

*The cost.* Measured with stand-ins (`direnv`, `mise`, `asdf`, `nvm` are
not installed on this machine), from a profile read from `/`: a `cd` in the
profile no longer moves the command (the guard comes back); a profile that
reads the folder's `.nvmrc`, or an activation that loads the folder's
`.mise.toml` while the profile loads, does not see them before the trust,
which is the point (both are files of the folder); a prompt that reads the
repository does not run in a command shell, and git finds no repository
before the trust anyway. `direnv` and `mise` hooks were already cleared.
The card says so ("your shell's start-up files are read outside the
folder").

**The limit, now.** What a start-up file does, it does from `/`, before the
guard: it reaches the folder only by naming it by an absolute path (a
profile that runs `~/work/project/node_modules/.bin/x`), which is the
person's own setting naming that folder. A `DEBUG` trap of the start-up
files fired after it, from the folder (corrected by the next addendum). A program the
agent runs that itself starts a login shell by its absolute path reads the
profile in its own current folder; a session that runs elsewhere (a `tmux`
server already running, a Terminal window) reads it there; the rules ask
for the commands that reach them. `dash`, `ksh`, `mksh` and `yash` start
only without their start-up files.

**Mutations.** On the head (`8b2fbfbfe`), in a copy, each run bounded in
time (`_pilot/trust/mutations10.log`): the 55 mutants of the previous
passes whose guard or test this pass touched (the guard, the shims, the
plugin's files, every sieve and end-to-end one) and 12 new ones (the
profile read in the folder by a shim or by the terminal's `bash`, the
runtime's `PATH` without them, the guard not coming back, a shim taking the
terminal's `bash` for the real one, the terminal's `bash` missing). 64 of
67 proven at the first run. Two, as in the previous pass, are not
observable by the end-to-end run, and are killed by the unit tests and the
sieve (H1, H1n, H3): the real runtime asks for the nested shells itself,
and a zsh hook left in place fails on the read-only `PATH`. (Written
"equivalent" at first: the word was wrong, the mutation does change what
runs, the end-to-end run cannot see it; the eighth audit replayed it.) One was a hole in the test: it ran the outer shim as a
login zsh, whose `path_helper` put the system's folders first and hid a
shim that took the terminal's `bash` for the real one; the test runs it
without `-l` now, and the mutant fails it. The other 86 mutants guard code
and tests this pass did not touch: the previous campaign holds for them.

## Addendum 2026-11-12 (evening): no trap of the start-up files runs in the folder

An eighth independent audit (9.5/10) found L1 closed, measured in the
foreground and the background, and one narrow defect left (D8): bash puts a
`DEBUG` trap back when a sourced file ends, and the return to the folder
was made inside the guard, a sourced file. A `DEBUG` trap of the start-up
files then fired again after the guard, from the folder: three times in a
background command, fifteen in the terminal's snapshot (`export -p`,
`declare -f`, `mv`, `cd`), and a trap naming `./dbg.sh` ran that file of
the repository, in bash 3.2 and 5.3 alike. The sentence of the previous
addendum ("A `DEBUG` trap of the start-up files still fires before the
guard's first line, from `/`") was wrong: it fired after it, from the
folder. Its essays are tests now (`code::rules::trust_audit8_tests`).

**The return to the folder is the last thing, at the top level.** The guard
no longer changes folder. Whoever sent the shell to `/` brings it back,
once every trap is gone:

- a shim, in the command string it builds: the guard, then `trap -` for
  `DEBUG`, `RETURN`, `ERR`, `EXIT` (bash) or `DEBUG`, `ZERR`, `EXIT` (zsh)
  at the top level, then the return (`PWD`, `OLDPWD`), then the command;
- the terminal's `bash`, for Hermes' snapshot: right after the line that
  sources the guard (the last of `shell_init_files`), it inserts the same
  `trap -` and the return; a login bash whose command does not source the
  guard is refused. It reads Hermes' prelude format
  (`_prepend_shell_init`), which the pinned source fixes.

A restored `DEBUG` trap still fires, but before the `trap -` line, from
`/`, where a relative path names nothing of the folder; zsh's
`TRAPDEBUG`, `TRAPZERR`, `TRAPEXIT` and `zshexit` are functions the guard
removes. The audit's other lead, `trap ':' DEBUG` in the guard, holds in
bash 5.3 but not in 3.2 (measured by the audit): with the return at the top
level it is not needed, and nothing remains for bash 3.2. The control words
of the shim's command string are now quoted (`\.`, `\trap`, `\cd`,
`\unset`, `\eval`): zsh reads its whole command string, aliases of the
start-up files and all, before it runs a line of it, so an `alias cd=z`
would have taken the return.

*Measured.* A unit test sets, in every start-up file, a trap of each kind
(bash `DEBUG`, `RETURN`, `ERR`, `EXIT`; zsh `TRAPDEBUG`, `TRAPZERR`,
`TRAPEXIT`, `zshexit`) that runs a file of the folder by a relative path,
and runs the terminal's snapshot (the prelude, the guard, `export -p`, a
failing command, Hermes' own `cd`, a `printf`), `bash -lic`, `bash -lc`,
`zsh -lic`, `zsh -lc` and nested shells through the shims, with bash 3.2
and with bash 5.3 (Homebrew's) first on `PATH`: no file of the folder runs.
The control: a return made before the traps are cleared, as the guard made
it, runs the folder's file.

**The end-to-end harness.** It made its working folders under the build's
target folder; with that folder under `/tmp` (a mutation copy with its own
target folder), the app refused them ("System folders can't be a working
folder") and every run failed. They are now under
`~/Library/Caches/subrosa-e2e/`, whatever `TMPDIR` or the target folder,
and each test removes its own.

**Mutants of the previous campaign, said exactly.** H1e and H3e are not
observable by the end-to-end run and are killed by the unit tests and the
sieve (H1, H1n, H3). The audit's mutant that removes zsh's hook arrays but
keeps `unfunction` survives the unit tests and the sieve, and is
equivalent: the arrays only name functions, and every function is removed
before them; `PATH` is read-only besides.

**Mutations.** On the head (`d78437838`), in a copy compiled in its own
target folder under `/tmp/srx/trust-p9`, each run bounded in time
(`_pilot/trust/mutations11.log`): the 66 mutants of the guard, the shims,
the terminal's `bash`, the plugin's files and every sieve and end-to-end
one, and 4 new ones (the shim or the terminal's `bash` coming back before
the traps go, a login bash taken without the guard, the shim's return word
unquoted). 68 of 70 proven at the first run; the other two are H1e and
H3e, not observable by the end-to-end run and killed in the same campaign
by H1, H1n and H3. Those two runs, green with the target folder under
`/tmp`, also show the end-to-end harness no longer depends on it.

## Addendum 2026-11-12: secret files, eighth pass (already readable, said exactly)

The seventh audit (7.5/10) found that "already readable" matched any
substring (`Hunter2024!` was left out because `Hunter2024!x` sat in a
README), did nothing outside git, and that `seed` and `mnemonic` were not
secret words. The rule is now said exactly.

**D7-1, a whole word, and the key beside a named value.** A value counts
as readable only as a whole WORD: the character before it and the one
after are neither a letter, a digit nor `_` (git searches with `-w`, and
each line it returns is checked again). A value of a field not named as a
secret is left out on that alone. A value of a field named as a secret is
left out only where the same line names its key too (without case): a
`.env.example` carrying the same value under the same name. A secret's
position with no key name (a `.netrc` password, a key's body) is never
left out. The log gives the counts left out, by kind of field, never the
values.

**D7-2, outside git, and the default credentials.** Outside a repository,
the same search reads the files `rg` reads by default (hidden files and
the project's ignore files left out), secret files left out, each through
the confined reader, within the same deadline, at most 20,000 files, 64
MiB in all and 1 MiB of each; never the home folder itself or the root.
And a closed list of 40 default credentials is never kept, even under a
field named as a secret, compared on the whole value without case,
because they protect nothing and keeping them refuses every text that
holds them: `password`, `passwd`, `pass`, `changeme`, `changeit`,
`postgres`, `postgresql`, `mysql`, `root`, `toor`, `admin`,
`administrator`, `secret`, `example`, `default`, `test`, `testing`,
`guest`, `user`, `demo`, `sample`, `dummy`, `letmein`, `welcome`,
`qwerty`, `123456`, `1234567`, `12345678`, `123456789`, `password1`,
`password123`, `admin123`, `secret123`, `pa55word`, `p@ssw0rd`,
`passw0rd`, `hunter2`, `foobar`, `redis`, `rabbitmq`.

**D7-3.** `seed` and `mnemonic` are secret words (`passphrase` already
was). A value of 12, 15, 18, 21 or 24 words of the BIP39 English list is
kept under any field, named or not, whatever its blanks; the list is
embedded (`bip39_english.txt`, from github.com/bitcoin/bips,
`bip-0039/english.txt`, sha256
`2f5eed53a4727b4bf8880d8f3f199efc90e58503646d9ff8eff3a2ed3b24dbda`, held by
a test). The strong roots `pass`, `passwd`, `secret`, `token`, `apikey`,
`accesskey`, `privatekey`, `credential` are also found glued at a word's
start or end (`DBPASS`, `USERPASS`, `ACCESSKEY`). Measured on the key
names of five projects' code and templates (1,226 distinct): 134 are named
as a secret, 3 only by a glued root, `KCPASS` rightly, `MAX_REFINE_PASSES`
and `PROJECT_PASSAGE_CHARS` wrongly: 2 false named fields in 1,226 names
(0.16 %), whose only cost is a lower threshold. And D1b, as it is: **a
single word in lower case is never a secret's shape, whatever its
length**; under a field not named, `correcthorsebatterystaplecorrecthorse`
is not kept.

**D7-4, measured honestly.**

- What "already readable" leaves out, per project (its realistic `.env`,
  fake secrets generated at run time, none of which may be left out, and
  none is): this worktree 3 of 4 values (0 named, 3 not named: the support
  address, the model, the releases repository); CarpeDiem 7 of 11 (0
  named, 7 not: five contract addresses, the sender address twice);
  Carpe Reporter 7 of 10 (0 named, 7 not: model names, a repository,
  paths); Carpe MCP 1 of 2 (1 named, beside its key in the template: the
  OAuth issuer); budget-engine 2 of 3 (0 named, 2 not).
- The adversary (`a_planted_secret_is_left_out_only_as_the_rule_says`):
  fake secrets no file holds are kept; copied into a tracked file without
  their keys, the one of a field not named is left out and the named one
  kept; beside its key in a template, the named one is left out.
- Outside git (`outside_git_the_code_and_benign_requests_go`), the seventh
  audit's ordinary development `.env`, the worktree's code sent as
  requests and the audit's 13 benign requests plus 4. (a) Served from an
  empty folder, where no search can leave anything out (D6-1b and the
  default credentials alone, the worst case): 0 of 3,561 source files
  refused, against 174 (5.6 %) in the audit; 0 of 17 benign requests. (b)
  Served from a copy of the code without `.git`, this test's own sources
  (which hold that `.env`) left out of the copy: 0 of 3,561, 0 of 17. In
  both, a secret made at run time is refused.
- The third-party measure: 1 of 24,779 at the final head (the
  repositories grew), unchanged in kind and, as the audit says, not
  representative.

**A defect the real turns found.** Outside git, the walk started from the
served file's folder and judged each file by its path within it: `config`
alone is no secret, so the served `.kube/config` was read as a source of
its own, and its token, beside its key, left out as already readable. The
walk now judges a file by its whole path too (`.kube/config` is a secret
file), so the served file is never read
(`the_served_file_itself_never_counts`); in a repository the list of
tracked secret files already left it out.

**D7-5, `credentials.db` read as its cells.** The database is opened from
memory, read-only, through the SQLite the app already links
(`libsqlite3-sys`, bundled by sqlx; `rusqlite` is not a dependency of this
app, and a second binding was not added): `sqlite3_deserialize`, so no copy
of a secret file is written. Tables only (views would run SQL), the schema
not trusted, a step budget, 50,000 cells and 8 MiB of text at most. Each
column of each row is a field named by its column; a cell that is JSON is
read as JSON. Its printable strings are read only when it does not open.
The access token `ya29.…` is now kept alone.

**D7-6 and D7-7, what the search reads and how far.** In a repository the
search reads git's INDEX (`git grep --cached`), not the working tree: a
change not added does not count, a file not tracked does not, a file added
does even before a commit. One deadline (five seconds) holds the whole
search, `ls-files` and `grep` together; git's output is read up to 8 MiB,
then its pipe is closed; what was found before a bound is left out,
everything else kept. Past 1,000 tracked secret files nothing is searched
and every value is kept. The prints are not recomputed when a value leaves
the project: a value public when the file was read stays unkept until the
next read of the file. A secret committed by mistake in a file that is not
a secret file (a `.env.example`) is readable, so it is not kept: it is
exposed already.

**The gate P3's needless asks, on 202 commands.** The commands this
repository documents (`tests/fixtures/documented_commands.txt`: its
`package.json` scripts, its Makefile, the shell blocks of its docs), judged
on the real worktree (`the_documented_commands_measured`): 0 asks for the
secret files (0 %); 58 allowed, 1 refused, and 143 asked by the engine's
other rules (programs it does not know: `vite`, `pnpm`, `cargo deny`,
fragments of Makefile lines), which are not the secret condition P3
measures.

**Verified at the final head** (`_pilot/secrets/verify10.sh`, every step
exit 0): clippy, the full test suite, the oracle, the real jail, the real
Hermes turns (13 formats), the CLI end to end, the real worktree, the
third-party measure, the counts per project, the measure outside git, the
benign corpus (0 of 19), the glued roots, the 202 documented commands, the
latency (9.0 ms per request of 786 KB, optimized), iOS and its simulator,
i18n, the ratchet, the duplicates and `make verify`. Mutations
(`mutate11.py`, on copies): 60 of 62 caught at the pass's first head; the
two others had a test renamed and an anchor that did not compile; aimed
again, with the mutant of the served-file defect, the nine of
`secret_public` are caught at the final head.

## Addendum 2026-11-13: the return trusts no word and no command of the start-up files

A ninth independent audit (9.5/10) found D8 closed, measured, and two
narrow defects with one cause: the shim's command string trusted the
*words* it wrote and the *commands* it called, while the start-up files
can redefine both. D9a: zsh reads a `-c` string whole before it runs a line
of it, aliases of the start-up files included, and a *global* alias
(`alias -g`) applies to any unquoted word, not only to a command's name:
`alias -g SUBROSA_ORIG_PWD='SUBROSA_ORIG_PWD; ./x'` ran a file of the
folder, from the folder, in every zsh a shim started. D9b: `enable -n trap`
(bash) or `disable trap` (zsh) made `\trap` a program that clears nothing,
so the traps fired after the return. Its essays are tests now
(`code::rules::trust_audit8_tests` kept, the new ones below).

**By construction, failing closed.**

- *One quoted word.* After the line that sources the guard (escaped and
  quoted words only: `\. '<guard>'`), a shim's command string holds one
  escaped `\eval` and one word between single quotes. That word is read
  only when `\eval` runs, after the guard has removed every alias (regular,
  global, suffix). The terminal's `bash` inserts the same `\eval '…'` after
  the guard's line of Hermes' prelude, then one line that ends the snapshot
  unless the return was made (`: "${__subrosa_back:?…}"`, which needs no
  command of the shell: a `\eval` or an `exit` disabled for good cannot let
  Hermes' script go on to its own `cd` with the traps set).
- *The shell's own commands, back and checked.* The guard first enables the
  commands it and the return use (`enable` in bash and zsh, `enable -r` for
  zsh's reserved words). The quoted word then checks that each is the
  shell's own (`type -t` in bash, `whence -w` in zsh) for a closed list:
  `.`, `trap`, `cd`, `unset`, `eval`, `builtin`, `command`, `enable`,
  `unalias`, `type` or `unfunction` and `whence`, `exit`, `alias`,
  `declare`, `echo`; and that no alias and no function is left (`alias`
  and `declare -F` empty in bash; `aliases`, `galiases`, `saliases`,
  `functions` empty in zsh). Only then does it clear the traps, come back
  to the folder and run the command. A check that fails runs nothing, from
  `/`, and exits 126 (127 when the start-up files disabled `eval` or `exit`
  together with `enable`, which leaves nothing that could run).
- *Measured on bash 5.3:* a trap cleared inside a command of a `||` list
  is put back after it, so nothing follows the `\eval` (no `|| exit`).

*Generated tests.* For every word of the command string a shim writes
(zsh's and bash's), a start-up file sets an alias of that word (global in
zsh, with `expand_aliases` in bash) that runs a file of the folder: 242
runs, none runs it; the control (the same global alias on a bare word of a
`-c` string) does. For every command of the list, alone and together with
`enable` (which the guard then cannot use), a start-up file disables it,
after setting traps, an alias and a function that run a file of the
folder, and one more profile hides bash from the guard (`unset
BASH_VERSION`, so no function is removed and only the return's check of
functions stands); through the shims of bash 3.2, bash 5.3 and zsh and the
terminal's snapshot: 238 runs, none runs a file of the folder, each either
runs the command or is refused (132 of them). The guard's own words are parsed with the start-up files' aliases
still set, but from `/`, where a relative path names nothing of the folder,
and the return's check refuses when one of them stopped the guard.

**Hermes' prelude, pinned.** A test runs `_prepend_shell_init` from the
pinned source (the fixture, byte for byte the installed runtime) on the
terminal's files and the guard, and gives the result to the terminal's
`bash`: accepted, back in the folder. A runtime that writes it otherwise
fails that test: an upgrade to handle. If it reached a person, the
terminal's `bash` would refuse the snapshot (126) before any start-up file,
Hermes would go on without a login snapshot, and that is no longer silent:
the code plugin logs it, and every command asks (`env_unknown` on its
card).

**The end-to-end harness** removes each run's folder when it goes out of
scope (a `Drop` guard), a failed assertion included; a test fails one on
purpose and finds nothing left.

**The `ERR` and `EXIT` clears of the shim and of the terminal's `bash`**
repeat the guard's, which bash does not put back when the guard's file
ends (only `DEBUG`): they are kept for depth, against a bash that would,
and no test can observe them (the audit's N1 and N2 survive, equivalent,
measured by running).

**Mutations.** On the head (`88f45da2b`), in a copy compiled in its own
target folder (`_pilot/trust/mutations12.log`): 80 mutants (the guard, the
shims, the terminal's `bash`, the plugin's files and code, every sieve,
end-to-end and harness one, and 7 new ones: a word left out of the
`\eval`, the type check removed, the alias and function check removed, the
snapshot going on without the return, the prelude's mark changed, the log
of a terminal without its snapshot removed, the `Drop` guard emptied). 76
proven at the first run. H1e and H3e, as before, are not observable by the
end-to-end run and are killed by H1, H1n and H3. The two checks survived
for want of a scenario, not of a guard: the test set its traps after
disabling `trap` (so none was set), and no profile left a function while
every listed command stayed the shell's own. The test now sets the traps
first and adds a profile that hides bash from the guard; both mutants fail
it on the next head.

## Addendum 2026-11-13 (evening): a second shell instead of a check

A tenth independent audit (9.5/10) found D9a closed and D9b half closed
(D10): the return's check that the shell's own commands were its own was
made with commands the start-up files can replace. `\type -t` falls back to
macOS' `/usr/bin/type` (a script whose `/bin/sh` answers "builtin" for any
builtin of its own) when `type` and `enable` are disabled; `enable` can be
a function; a program can sit first on `PATH` or in the hash table. With
`enable -n trap type enable` the check passed, `\trap -` failed, and the
start-up files' traps fired in the folder. And the guard called `enable`
before it removed functions (D10b). A proof made with a witness the
adversary can replace is not one.

**No witness at all: two shells.** A shim given a command, for a shell that
reads start-up files (zsh, or a login or interactive bash), and the
terminal's `bash` for Hermes' snapshot now start two shells:

1. *The first* reads the start-up files (and, for the snapshot, the files
   Hermes sources), from `/`, and runs nothing but one pipeline of
   programs named by their path (`/usr/bin/printf`, `/usr/bin/env -0`,
   `/usr/bin/base64`), all words quoted: a path is never a function, an
   alias, a builtin or a hash entry. It prints its exported environment
   between two marks on its output (a login interactive bash closes any
   other descriptor it is given, measured). Whatever the start-up files
   did to that shell (traps, functions, aliases, disabled builtins, hash
   entries, options) dies with it.
2. *The second* is started without any start-up file (`--noprofile
   --norc`, `zsh -f`): its commands are its own. It takes that environment
   back, never the variables that would run code or change the shell
   (`BASH_FUNC_*`, `BASH_ENV`, `ENV`, `SHELLOPTS`, `IFS`, `PS4`,
   `PROMPT_COMMAND`, `CDPATH`, `ZDOTDIR`...) nor the runtime's own for a
   folder not trusted (`GIT_DIR`, the toolchains', `untrusted_env`), then
   sources the guard, comes back to the folder, and runs the command (or
   Hermes' script). The caller's options that read start-up files (`-l`,
   `-i`, `--rcfile`...) are not given to it; the others (`-e`, `-u`, `-x`,
   `-o pipefail`...) are.

The checks of the previous addendum, and the snapshot's stop, are gone with
what they guarded against: nothing in the second shell was touched by the
start-up files. The guard still clears what it cleared, now as depth (it
calls `\builtin enable`). A shell that reads no start-up file (`bash -c`,
`dash`, `ksh`) needs no first shell. What the person loses before the
trust, besides what the card says: the start-up files' shell variables,
functions, aliases and options (only their exported environment reaches
the command), and their output (the first shell's output is read for the
marks only).

*Measured.* A generated test sets, for each of 23 commands of bash and 23
of zsh that the guard and the two shells use or that macOS ships as
programs (`type`, `cd`, `command`, `hash`, `read`, `alias`, `unalias`), and
for each pair of them, traps that run a file of the folder, a function of
the same name, a program of the same name first on `PATH` and in the hash
table (answering "builtin"), and disables it; through the shims of bash 3.2,
bash 5.3 and zsh and the terminal's snapshot: 2,208 runs, no file of the
folder runs, and every one runs the command, in the folder. The audit's
profiles (`enable -n trap type enable`; `enable -n trap; enable() { :; }`)
are in the earlier generated test too. The tests of the previous passes
(traps of every kind, aliases of every word, the neutral folder, the
prelude) all pass unchanged.

**The import fails closed (security review, 2026-11-14).** The first form
of the import skipped a short list of names, open by nature: it let
through `BASH_LOADABLES_PATH`, `BASH_XTRACEFD`, `PS0` to `PS3`, `INPUTRC`,
`EXECIGNORE`, zsh's `NULLCMD`, `READNULLCMD`, `STTY`, `TMPPREFIX`, and,
above all, zsh's lower case parameters tied to a variable (`export
fpath=…` sets `FPATH`, which the list refused). It now reads each name in
two steps:

1. *A rule of form*: only `[A-Z_][A-Z0-9_]*`, written with the letters
   spelt out (no range a locale could stretch). That closes the tied lower
   case parameters (`fpath`, `path`, `cdpath`, `module_path`, `manpath`,
   `mailpath`, `psvar`...), every variant of case of the runtime's own
   names, and `BASH_FUNC_name%%`, at once. Its cost, measured: of the 49
   names of the environment this pass ran in, 4 are not of that form, all
   set by macOS for the process (`__CFBundleIdentifier`,
   `LaunchInstanceID`, `NoDefaultCurrentDirectoryInExePath`,
   `OSLogRateLimit`), none by a profile; they reach the command anyway, as
   the runtime's own environment, which the import does not touch. The
   test homes hold none. Another person's environment was not measured.
2. *A closed list* (`SHELL_SPECIAL_NAMES`): every parameter bash (3.2 and
   5.x) and zsh (5.9) treat specially, upper case, taken whole from their
   documentation, cited in the code (bash(1) "Shell Variables"; zshparam(1)
   "PARAMETERS SET BY THE SHELL" and "PARAMETERS USED BY THE SHELL"),
   save `PATH` (which the guard then cleans) and the locale (`LANG`,
   `LC_*`, which name no program); then the runtime's own variables for a
   folder not trusted.

Why not a list of what may pass: a person's environment is arbitrary (a
tool's token, a project's setting, a locale), and a list of allowed names
would drop most of it, or grow until it was not closed either. Form, then
a list closed by the shells' own documentation, is the tightest bound that
keeps it: the names a shell gives a meaning to are finite and written
down; the others are only data to the shells. What is left are variables a
*program* reads (`NODE_OPTIONS`, `PYTHONPATH`, `DYLD_*`): the person's
setting, as before this pass (the terminal's snapshot carried them too),
and the rules ask for a command that sets one.

*Measured.* A generated test exports, in the start-up files, each name of
the list, each tied lower case parameter of zsh and each of the runtime's
own variables, one at a time, with a value that names a file of the folder
by a relative path, and runs, in the second shell of bash and of zsh, a
command that would run zsh's `NULLCMD` and `READNULLCMD` and prints its
environment: no variable carries the value, nothing of the folder runs,
and an ordinary name (`FOO_BAR`) is taken back.

**Mutants of the previous campaign.** The checks are gone, so are the
audit's M6 (`trap` out of the bash list) and the previous D9b, D9b2, D9c
mutants: they have no object. The audit's equivalence judgments: N1b and
N2b (`ERR` kept by the shim, `EXIT` by the terminal's `bash`) were
equivalent because the guard's clear held; now the second shell has no
start-up file's trap at all. N4b (`cd` unescaped in the quoted word) was
equivalent because aliases and functions were removed before the `\eval`;
the second shell has none. M8 (`galiases` not checked) was equivalent
because `unalias` was in the list the check refused on; the check is gone.

**Mutations.** On the head (`384017c97`), in a copy compiled in its own
target folder (`_pilot/trust/mutations13.log`): 76 mutants (the guard, the
shims, the terminal's `bash`, the plugin's files, every sieve and
end-to-end one, and 10 new ones: the second zsh reading its start-up
files, the second shell keeping `-l`, the terminal's second bash reading
the profile, the runtime's own or a special variable taken from the
start-up files, the rule of form removed, a name dropped from the list,
the list not applied). 65 proven at the first run. Seven are equivalent by
construction and said so in the log: the guard's clearing of hooks,
functions, aliases and the zsh trap (it now runs only in shells that read
no start-up file, kept as depth), a login `ksh` not refused (it reaches no
first shell and its second drops `-l`), and the second shell keeping `-l`
(its own `--noprofile --norc` and `-f` win). H1e and H3e are, as before,
not observable by the end-to-end run. Two were holes in the tests: a
nested bash that lost the start-up files' environment, which the test did
not check, and the generated test of special names, which read its names
from the list under test; it now has its own copy of the documentation's.
Both mutants now fail: the special names on the next head (`5b8c0772f`),
the nested bash on the one after (`c751d7857`), because the first fix
checked a variable the outer shell had already exported; the test now
counts each read of a start-up file.

## Addendum 2026-11-13: secret files, ninth pass (the cost of a public setting)

The eighth audit (7.5/10) found that public settings with a secret's
former shape were kept under fields not named (`gpt-4o-mini`,
`kimi-k2-7-code`, `postgres:16-alpine`, `web@1.4.2`), and that the proxy
searched the whole body, the `model` field included: a model whose name
was kept refused every request sent to it.

**D8-1, the proxy leaves out only the routing fields.** A first build
listed the fields to search (`messages`, `system`, `tools`...); the
automatic review found that a list of fields searched is open by default:
a field it does not name (`response_format`, the `contents` and
`systemInstruction` of other APIs, a field yet to come) was never
searched. Turned over: the whole body is searched, and only a closed list
of routing fields of its root is left out, when their value is a scalar:
`model`, `provider`, `stream`, `temperature`, `top_p`, `top_k`,
`max_tokens`, `max_completion_tokens`, `n`, `seed`, `stop` as a boolean,
`tool_choice` as a string, `stream_options`, `reasoning_effort`, `user`.
They set where and how a request goes and no model reads them as text; a
model's name kept as a value would otherwise refuse every request sent to
that model. An object or an array is searched even under one of these
names (`only_scalar_routing_fields_are_left_out`).

**D8-1, a secret's shape under a field not named, one of two.** (a) A
known token's prefix, from a closed list derived from the public rules of
gitleaks (`config/gitleaks.toml`, its v8 series; this pass had no network,
so the list was written from those rules as published, not fetched), plus
this app's `cdm_`: AWS `AKIA` `ASIA` `ABIA` `ACCA`; GitHub `ghp_` `gho_`
`ghu_` `ghs_` `ghr_` `github_pat_`; GitLab `glpat-` `gldt-` `glptt-`
`glrt-` `glsoat-` `glcbt-`; Slack `xoxb-` `xoxa-` `xoxp-` `xoxr-` `xoxs-`
`xoxe-` `xapp-`; Stripe `sk_live_` `sk_test_` `rk_live_` `rk_test_`
`whsec_` (never `pk_`); OpenAI and Anthropic `sk-` `sk-proj-` `sk-ant-`;
Google `AIza` `ya29.` `1//0`; SendGrid `SG.`; Hugging Face `hf_`; npm
`npm_`; PyPI `pypi-`; Shopify `shpat_` `shpss_` `shpca_` `shppa_`;
DigitalOcean `dop_v1_` `doo_v1_` `dor_v1_`; Doppler `dp.pt.`; Linear
`lin_api_`; Postman `PMAK-`; Databricks `dapi`; Sentry `sntrys_`
`sntryu_`; Grafana `glc_` `glsa_`; Atlassian `ATATT`; Pulumi `pul-`;
Vault `hvs.` `hvb.`; age `AGE-SECRET-KEY-1`; a JWT `eyJ`; Carpe Diem
`cdm_`. (b) Twenty characters or more, at 3.0 bits per
character or more, and not made of segments that read as words or
versions joined by `- . : @ / _ ~`, each segment a word (letters only),
a version (digits, or `v` then digits), a short tag of three characters
at most mixing letters and digits (`k2`, `4o`), or a known word of a
closed list (`arm64`, `utf8`, `sha256`); one segment of four characters
or more mixing letters and digits otherwise (`ab12x9`) makes the value
not public, and it follows the rule of twenty characters and the entropy
(narrowed after the review, which found that random segments would have
been left out): `kimi-k2-7-code`,
`postgres:16-alpine` and `web@1.4.2` never pass. Measured (`the_unnamed_threshold_is_measured`) on two corpora. 3,000
tokens generated in hex, base62 and base64 at 20 to 64 characters: their
bits per character run from 2.81 (1 % under 3.15, median 4.22); 3.5 would
let only 89 % through (a hex token of twenty characters sits lower), 3.0
lets 99.8 %. The values of 20 characters or more under fields not named
in 52 public templates (`.env.example` and its kin in the five projects
and the packages they install): 351, all at 3.0 bits or more; the shape
keeps 144 of them, all nine EVM contract addresses repeated across
templates (`0x` and forty hex characters), at any threshold from 2.8 to
3.5. Those addresses are public and are kept outside git (in git, already
readable leaves them out): the one class left, said here rather than
turned into a third condition. Under
a field named as a secret nothing changed. The public forms of the
earlier passes (a region, a host, words in lower case, a section line, a
public OAuth client) could no longer change anything under a field not
named, none having this shape: they were removed. A tfvars inline map
(`db = { password = "x" }`), which the earlier rule caught only through
its pieces, is now read as fields.

**D8-1, measured** (`public_settings_are_not_kept_in_git_or_outside`): a
`.env` naming models, Docker images, versions, a public Supabase address,
a bucket, regions and a host, served from this worktree (in git) and from
an empty folder (outside git): 0 of 3,562 source files of this worktree refused,
in git and outside git, and 0 of 14 requests naming those settings; the
secret, made at run time, refused in both.

**D8-2, a hostile SQLite database.** A schema that declares a generated
column (`GENERATED ALWAYS AS`, or `AS (...)`) or a virtual table is
refused before any row is read, and its printable strings are read
instead, bounded. Before any query, no value may exceed 64 KiB
(`SQLITE_LIMIT_LENGTH`) nor a statement 64 KiB (`SQLITE_LIMIT_SQL_LENGTH`);
the page cache is 1 MiB, at most 50,000 cells and 8 MiB of text are read.
The comment now says what `trusted_schema = OFF` does: it stops, from the
schema, every function not marked innocuous and every virtual table; it
does not stop `printf` or `zeroblob`, which are innocuous, and which made
the audit's 100 MB cell. Measured on the audit's own databases
(`make_hostile_db.py`): the generated column (`printf`, 100
MB), the `zeroblob` column and the FTS5 table are refused (`None`), 200,000
rows give 50,000 cells, the view is never read, no value kept exceeds 64
KiB, and the process's peak resident memory goes from 19 to 41 MiB (the
audit measured 337 MiB).

**D8-3, a recovery phrase in its canonical form.** A phrase numbered,
written with commas, hyphens or line breaks, in any case, is kept as
written and in its canonical form (the words in lower case, numbers left
out, single spaces), which an echo written with spaces matches.

**D8-4, the card says it.** The card that asks before a secret file is
read says, in one sentence translated in the five languages, that a few
default passwords (`password`, `changeme`, `admin`) are not protected,
with a link to this ADR.


**Mutations, on a copy of the head.** 71 mutants (`mutate12.py`), in
eight batches bounded to 45 minutes, on a `git archive` copy of
`daf8bf2f6`: 68 caught. The three that lived were tests the ninth pass
had emptied, not rules left unguarded: A5 (a query value under a field
not named) was caught first by the reading of `k=v` pairs, which an
address alone does not reach; G1 (already readable) leaned on
`kimi-k2-7-code`, which is no longer kept at all; V1 (a field added to
the routing list) was tried with an object `response_format`, which is
never left out. Each test gained the case that only its guard decides (an
address alone with `?ref=`, a value of a secret's shape the project
shows, a scalar `response_format`), and a mutant V1b was added (any
scalar field of the root left out). Replayed on a copy of `9088cc8a6`:
A5, G1, V1 and V1b caught, 4 of 4. The mutants of the review (V1 to V3,
U1 to U6) run against code that has not changed since.

**Verification, exit codes** (`verify11.sh`, head `9088cc8a6`): clippy
0; the whole suite 0 (2,794 passed, 0 failed); the oracle 0; the real
jail 0; three real Hermes turns 0 (75 s); the CLI end to end 0; the real
worktree 0; third-party false positives 0 (1 file of 24,779); per project
0; outside git 0 (0 of 3,561 files, 0 of 17 requests); the 403 corpus 0
(0 of 19); glued roots 0; documented commands 0; the threshold 0 (99.9 %
of 3,000 generated tokens at or above 3 bits, 144 public values kept,
the same EVM addresses); public settings 0 (0 of 3,562, 0 of 14, in git
and outside); the hostile databases 0 (peak resident memory 19 to 42
MiB); latency 0 (14 ms for a 786 KB request); iOS 0 and its simulator 0;
i18n 0; the ratchet 0; duplicates 0. `make verify` gave 2 on its first
run (a line of the D8-4 test left unformatted, fixed), then 2 again: four
`jail_reaper` tests refused by their own gate ("would have frozen group
…") while another lot's mutation campaign ran on the machine; alone
they pass (22 of 22, exit 0), and `make verify` then gave 0 (vitest 554
files, 6,844 tests; the Rust lib 2,794 passed). The batches of the
campaign ran longer than 45 minutes by the wall clock while the machine
slept on battery: the bound counts the time awake.

## Addendum 2026-11-12: secret files, tenth pass (what a framework publishes, what a public identifier looks like)

The ninth audit (8.5/10, gate P3 passed with a reserve) found two classes
of public values still kept as secrets: a framework's public keys under
the names it publishes (D9-1), and public identifiers that have a
token's shape under a neutral name (D9-2, the reserve: five contract
addresses served outside the repository that cites them refused 6.4 % of
its files). It also asked for the threshold to be written (D9-3), for a
recovery phrase to be read canonically on the request's side too (D9-4),
for the card's sentence on default passwords to be exact (D9-5), and for
the schema of a database to be asked of SQLite rather than read as text
(D9-6). Its probes (`essais9/`) are tests now
(`the_ninth_audits_cases`, `the_ninth_audits_body_fields`,
`a_recovery_phrase_is_found_however_the_request_writes_it`, the ninth
audit's databases in `the_hostile_databases_measured`).

**D9-1, a name a framework publishes.** A variable whose name starts with
a publication prefix is written by its framework into the code every
browser downloads: its value is public by construction. A closed list,
tested, compared in its case at the start of the name: `NEXT_PUBLIC_`,
`VITE_`, `REACT_APP_`, `EXPO_PUBLIC_`, `NUXT_PUBLIC_`, `PUBLIC_`
(SvelteKit, Astro), `GATSBY_`. Under such a name a value is kept only
when it is a secret put there by mistake: a token whose prefix is a
secret's (the closed list of the ninth pass, `sk_live_`, `sk-`, `ghp_`,
`github_pat_`, `AKIA` and the rest; `pk_live_` and `pk_test_` were never
in it), a recovery phrase, or the password of an address's `user:pass@`.
Two prefixes of that list are left out under these names: a JWT (`eyJ`)
and a Google browser key (`AIza`). The Supabase anonymous key is a JWT
and a Firebase web key starts with `AIza`, and both are meant to be
published. A `service_role` key put under `NEXT_PUBLIC_` would be a JWT
too, and it would not be kept. That is deliberate: once a key is under
such a name it is already in the bundle every visitor downloads, so
keeping it here would protect nothing, and refusing every request that
names the anonymous key would cost a great deal. The six keys of the
audit (Supabase anonymous, Firebase web, `pk_live_`, Mapbox `pk.eyJ`,
PostHog `phc_`, Algolia search) are no longer kept;
`NEXT_PUBLIC_X=sk_live_...` is, under each of the seven prefixes
(`a_published_name_keeps_only_a_secret_put_there_by_mistake`). A Sentry
DSN under a published name (its public key as the address's user, no
password) is not kept.

**D9-2, public forms, under a neutral name only.** A closed list of exact
forms, anchored at both ends, tested with their near misses
(`the_public_forms_are_exact`): an EVM address, `0x` and exactly forty
hex (a private key has sixty-four and stays kept); an image digest,
`sha256:` and sixty-four lower case hex, alone or after an image's name
and `@`; an IPFS CID, `Qm` and forty-four base58 (v0) or `bafy` and
fifty-five lower case base32 (v1 with SHA-256, fifty-nine characters); a
Firebase app identifier, `1:<digits>:(web|ios|android):<hex>`. Under a
name that says a secret nothing changes: `PRIVATE_KEY=0x` and forty hex
stays kept, and so does the audit's own `TOKEN_CONTRACT=0x...`, `TOKEN`
being a secret's word. Two shapes are deliberately not public forms: a
bare forty hex, because it is also the shape of a commit and of the old
GitHub tokens, and a UUID, because some API keys are UUIDs (Heroku's).
Both stay kept under any name.

Measured on CarpeDiem (`public_identifiers_served_outside_their_repository_cost_under_one_percent`,
read only: its tracked files and its two `.env.example`). A `.env` holding
its five most cited EVM addresses under neutral names and the lines of
its two `.env.example`, served from an empty folder outside the
repository, so that "already readable" leaves nothing out. 1,223 tracked
text files were read (of 1,275 tracked). The five addresses are in 89 of
them (7.28 %), and 5 files are refused (0.41 %, under the target of 1 %):
the two `.env.example` themselves, a README, `operator/src/config.ts`
and a mailer test. They hold the templates' placeholders under names
that say a secret (`JWT_SECRET=change-this-...`,
`OPERATOR_PRIVATE_KEY=0x_your_...`), which the named rule keeps on
purpose. The secret made at run time is refused. The 52 public templates
of the threshold's measure: 144 values with a secret's shape under
neutral names, all EVM addresses, of which the whole rule now keeps 0
(the measure asserts it).

**D9-3, what the threshold lets through under a neutral name.** Under a
name that does not say a secret, a value without a known prefix is kept
only from twenty characters, at 3.0 bits per character, and when it is
not made of words or versions. So these pass: a hex of fewer than twenty
characters (`a3f9c2e1b7d4f608`), a short base62 (`Kq8zP2mX9vL3nR7tW4`,
eighteen characters), a key made of words and dashes however long
(`correct-horse-battery-staple-99`, `Amber-Falcon-River-Moon-42`), and a
dotted token of letters only. Each of them is kept as soon as it sits
under a name that says a secret (`WEBHOOK_TOKEN`, `SERVICE_SECRET`,
`INVITE_KEY`, `SIGNING_KEY`), and the tests hold both sides
(`the_ninth_audits_cases`).

**D9-4, a recovery phrase on the request's side.** The text of a request
(the strings of its JSON body, or the body as sent) is read once more in
the form a phrase is kept in. Every run of twelve BIP39 words or more,
broken only by blanks, numbers and `, . ; : - ) ( /` (the separators
`bip39_phrase` reads), is written in lower case with single spaces, and
the kept phrases are looked for in those runs. A phrase of 12, 15, 18,
21 or 24 words is found as part of a run, which covers every window of
those lengths at once. Only consecutive BIP39 words are written, in one
linear pass, and no word longer than eight letters is looked up. A phrase
served with spaces is now refused when it is echoed with commas,
numbered, one word a line or in capitals, and so is a phrase served
numbered or with commas. Half of a 24-word phrase is not refused, by
construction: twelve unknown words of twenty-four still leave 132 bits.
A phrase split across two messages is not found either, as before.
Measured on 1 MiB (`bench10`, release): the BIP39 view adds 3.3 ms to an
ordinary request (9.8 ms for the three earlier views) and 9.5 ms in the
worst case, a request made of BIP39 words only. Both figures include
decoding the body again, which the app does not repeat. In the debug test
(`the_cost_of_the_bip39_view_is_measured`), the whole search takes
149 ms and 192 ms.

**D9-5, the card's sentence.** "They protect nothing" was too strong for
`welcome` or `p@ssw0rd`, which are weak but sometimes real. The card now
says: "A few passwords, such as password, changeme or admin, are not
protected here because they appear everywhere: they are default or very
common passwords, which an attacker tries first", in the six languages
of the catalog.

**D9-6, the schema asked of SQLite.** Generated columns and virtual tables
are no longer found by reading the schema's text, which a comment could
disguise (`AS/**/(`). SQLite is asked instead, as it parsed the schema. A
virtual table is any table that `pragma_table_list` does not call a
table or a view (`virtual`, and the `shadow` tables a virtual one keeps),
a table of `sqlite_schema` without a page of its own (`rootpage` 0 or
less, or null), or SQL that SQLite wrote as `CREATE VIRTUAL`. A generated
column is one that `pragma_table_xinfo` reports with `hidden` 2 or 3. The
virtual tables are asked first, because `pragma_table_xinfo` would open
one. When SQLite cannot answer, the database is refused too
(`the_schema_is_asked_of_sqlite_not_read_as_text`: a comment, a mixed
case, line breaks and a quoted table name are refused, and a plain table
whose column is named `generated` and whose default holds ` as (` is
read, which the text rule refused). `SQLITE_LIMIT_LENGTH` now has a test
of its own (`no_cell_over_64_kib_is_ever_read`): a stored cell of
64 KiB + 1, 100 KiB or 1 MiB is never read, whole or in part, and one of
exactly 64 KiB is. The ninth audit's databases: `gen_comment.db` is
refused like the others, and no value kept exceeds 64 KiB. Peak resident
memory went from 19 to 51 MiB over the ten databases (`stored_big.db` is
5 MB and is read whole by this measure, whereas the app reads 256 KiB).

**Mutations, on a copy of the head.** 27 mutants (`mutate14.py`), in two
batches bounded to 45 minutes, ran on a `git archive` copy of `c44c7c239`.
The reaper's barrier in the copy was compared byte for byte with the
committed one before each launch and never mutated, and each mutant ran
its one test only. All 27 were caught. P1 to P7 cover the published
names: the list ignored, a prefix dropped, the publishable tokens kept,
the secret tokens not kept, the phrase and the password under such a
name, a case-blind match. F1 to F7 cover the public forms: ignored, an
EVM address of any length, a digest of any case, the base58 alphabet, the
CID's length, the Firebase platform, the image's name. B1 to B5 cover the
BIP39 view: off, punctuation, numbers, thirteen words, a run unbroken by
an unknown word. S1 to S5 cover SQLite: the length limit removed or
raised, the schema not asked, either kind of generated column, the
virtual tables. C1 puts the old sentence back on the card. The next
commit (`028285296`) changes only a fake DSN in a test (see below). The
six mutants P1b to P6, which run that test or its neighbours, were
replayed on a copy of it: 6 of 6 caught.

**Verification, exit codes** (`verify12.sh`, head `c44c7c239`, the lib's
test binary copied and its sha256 unchanged across the series): clippy
0; doc tests 0; the oracle 0; the real jail 0; real Hermes turns 0
(`secret_turn_tests`, 25 s); the CLI end to end 0; the real worktree 0;
third-party false positives 0 (1 file of 24,779); per project 0; outside
git 0; the 403 corpus 0 (0 of 19); glued roots 0; documented commands 0;
the threshold 0; public settings 0 (0 of 3,562, 0 of 14, in git and
outside); the cost on CarpeDiem 0 (0.41 %); the hostile databases 0;
latency 0; iOS 0 and its simulator 0; i18n 0; the ratchet 0; duplicates
0. Three steps gave 101, 101 and 2 on the first run: the lib suite (4 of
2,804), the integration tests and `make verify`. In each, the failures
were path confinement tests, because the run's `TMPDIR` was
`/tmp/srx/secrets`, a folder that the path confinement refuses by name
(as it should). Rerun with `TMPDIR=/tmp/srx/secrets-p10` (`verify12b.sh`):
the lib suite 0 (2,804 passed), the integration tests 0, `make verify` 0
(vitest 554 files, 6,844 tests). Outside git, one file of 3,561 was
refused: this pass's own D9-1 test, which reused the fake Sentry DSN of
the measure's `.env`. That test now has a DSN of its own (`028285296`),
and outside git, rerun on a fresh copy of the binary, refuses 0 of 3,561;
the secret suite 0, public settings 0.

## Addendum 2026-11-12: secret files, eleventh pass (the value's form decides, its name sets the threshold)

The tenth audit (8.5/10, gate P3 passed with two reserves) found one
cause behind its defects: a field's name decided too much, both ways.
Under a name that says a secret (`auth`, `token`), any value of four
characters or more was kept whole, a public address included: the
author's own cost test failed at 7.94 % on Carpe MCP, which keeps its
OAuth issuer under `CARPE_OAUTH_ISSUER`, and an EVM address under
`*_TOKEN_ADDRESS`, the naming of CarpeDiem's own scripts, cost 2.70 %.
Under a published name, almost nothing was kept, with exceptions added
one by one: a PEM private key, a `service_role` JWT and a `Password=` all
went. The rule now runs the other way: the value's form decides first,
and the name only sets how sensitive the reading is. The audit's probes
(`essais10/`) are tests (`the_tenth_audits_cases`,
`the_tenth_audits_bip39_echoes`, its databases in
`the_hostile_databases_measured`).

**D10-4, under any name.** (a) The exact public forms of the tenth pass
(`0x` and forty hex, `sha256:` and sixty-four hex, an IPFS CID, a
Firebase app identifier) are public under every name, a name that says
a secret included, and in a file whose format is not known. An EVM
private key has sixty-four hex characters, not forty, and no known token
is written `0x` and forty hex: `TOKEN` in a name means an ERC-20 there,
and the name cannot make an address secret. A private key cut to forty
hex reads as an address: 96 unknown bits remain, as the audit said.
(b) An address is never kept whole, under any name. It is cut, and only
its elements that are secrets are kept, the name setting the threshold
as it does elsewhere:
- the scheme, the host and the port are never kept, under any name;
- the password of `user:pass@` is kept under any name from four
  characters, as before;
- the value of a parameter whose name says a secret (`token`, `key`,
  `secret`, `password`, `auth`, and, for a parameter only, `sig`,
  `signature` and `code`, too common in a variable's name, `ZIP_CODE`, to
  name a field) is kept by the rule of a named field;
- under a name that says a secret, every other piece (the user, a
  segment of the path, a parameter's value, the fragment) is kept by the
  rule of a named field (four characters, not trivial, not a public form)
  unless it is made of words; a piece that mixes letters and digits
  outside a public form is kept (`WEBHOOK_SECRET=https://x.io/hook/ab12cd34`
  keeps `ab12cd34`, an unprefixed token as the user of `GIT_TOKEN` is
  kept);
- under a neutral name, every other piece, the user included, is kept
  only with a secret's shape (a known prefix, or twenty characters at the
  measured entropy and not made of words).

"Made of words" is written once (`made_of_words`): letters only
(`realms`, `callback`), one known word that mixes letters and digits
(`oauth2`, from the closed list of D8-1), or segments that read as words
or versions joined by `- . : @ / _ ~` (the `segmented_identifier` of
D8-1: `x-access-token`, `api.v2`). `NEXTAUTH_URL=http://localhost:3000`,
the issuer under `CARPE_OAUTH_ISSUER` (`/realms/carpe`),
`AUTH_CALLBACK=https://app.x/api/auth/callback`, a `TOKEN_ENDPOINT` and a
Keycloak URL keep nothing; the secret segment of a Slack or a Discord
webhook, `?token=abc123def`, `?sig=`, `?code=` and the token of
`https://x-access-token:<token>@github.com` are kept
(`an_address_is_judged_by_its_elements_under_any_name`). A first build
judged the pieces under a secret's name by a secret's shape and the user
by a known prefix only; the review found that it let a short secret
segment and an unprefixed token as the user go, and the rule above
replaced it before the pass ended. What this rule leaves: under a
neutral name, a short secret in an address's path (fewer than twenty
characters, no known prefix) is not kept, nor is a secret made of words
under any name.

Measured on five repositories with the cost test
(`public_identifiers_served_outside_their_repository_cost_under_one_percent`,
now asserted on each). For each one, a `.env` holds its five most cited
EVM addresses under `*_TOKEN_ADDRESS` names and the lines of its
`.env.example` files, served from an empty folder outside it. The
refused share of each one's tracked files: CarpeDiem 5 of 1,223
(0.41 %, its two templates and three files that repeat their
placeholders under names that say a secret), Carpe MCP 0 of 63 (was
7.94 %), Carpe Reporter 0 of 100, budget-engine 0 of 27, this worktree 7
of 3,708 (0.19 %, its `.env.example` and the documentation that quotes
it). The same figures after the correction of the address rule. Third
party false positives: 0 files of 24,780 (one before). Outside git, this
worktree's files after the ordinary development `.env`: 4 of 3,561
(0.11 %, 0 before). Under `SENTRY_DSN`, a name that says a secret, the
DSN's key (32 hex) is now kept, and the measure's fake key is the same
string as a fake trace identifier in three frontend tests.

**D10-1, under a published name: one closed rule.** A value under a
published name is kept if and only if it bears an explicit marker of a
secret, from a closed list: a token with a secret's prefix; a PEM
private key (`-----BEGIN ... PRIVATE KEY-----`); the password of
`user:pass@`; a `password=` or `pwd=` parameter, in any case, of an
address or a connection string; a recovery phrase; a JWT whose decoded
payload names a role other than `anon` (Supabase's `service_role`), or
any JWT whose payload does not decode to an object. The publishable
forms are exempt, as a closed list too: `pk_live_`, `pk_test_`, Mapbox
`pk.`, `AIza`, `phc_`, and a JWT of role `anon` or of no role. The rule of
entropy alone never applies under a published name: a key of 32 hex
under `VITE_ALGOLIA_SEARCH_KEY`, or under `NEXT_PUBLIC_SERVICE_SECRET`,
passes, because by naming the value so the person declared it public. A
secret without a marker put under such a name is therefore not kept;
that is the boundary, written. The four leaks of the audit (a PEM private
key, a `service_role` JWT, an ADO `Password=`, a Mongo `?password=`) are
kept, and the six public keys of the ninth audit still pass
(`a_published_name_keeps_only_a_secrets_explicit_marker`). A lower case
prefix or a prefix inside the name is not a published name, and the
ordinary rule keeps the value.

**D10-5, said exactly.** The tenth pass justified leaving a
`service_role` key under `NEXT_PUBLIC_` with "already in the bundle every
visitor downloads". That was too strong: a framework writes into the
client's code only the variables that code reads, and a local `.env` is
not always deployed. What is exact is this: the framework's convention
declares public every variable under such a prefix, and the framework
writes into the client's code those that this code reads. The question
no longer decides anything: D10-1 keeps a `service_role` JWT.

**D10-3, a SQLite reading in three states.** `each_cell` now says how
each query ended: done (`SQLITE_DONE`), stopped by the caller (the cap of
50,000 cells or 8 MiB of text), or failed (it did not prepare, or a step
returned anything but a row: a corrupt page, a value over the limit, the
step budget). A reading is complete only when every query ran to its
end; otherwise it is partial, or failed when nothing could be read (not
a database, a schema that computes). Partial and failed readings read
the printable strings as well, bounded as before, and both sets of
values are kept. In those strings a cell's text touches what precedes it
in its record (a type byte, the cell before it): a known token found
within the first 256 bytes of a token is kept from its prefix on too, so
an echo of the token alone is found (the D7-5 defect, on this path).
The token after 50,000 cells and the token after a corrupt page are kept
(`a_partial_database_reading_reads_its_strings_too`); a complete
reading reads no strings. On the audit's databases, `rows.db` of the cap
keeps `ya29.FAKE-after-the-cap-...` and `corrupt.db` keeps
`1//0gFAKEwithoutrowid...`. The databases refused by their schema
(`unknown_module.db`, `view_on_vtab.db`, `stored_gen.db`, `fts.db`) now
also keep the token without its type byte.

**D10-2, the BIP39 view.** One automaton reads a phrase for the value
and for the request alike, in one pass over the bytes. Each run of ASCII
letters is a word. Between two words, anything that is not a letter is a
gap, as long as it is 16 bytes or less: blanks of any kind, Unicode's
included (a no-break space, a zero width space), numbers, punctuation,
quotes, JSON, Markdown, an HTML tag or entity (`<li>`, `&nbsp;`) and a
JSON escape (`\n`, ` `). A longer gap breaks the run. A phrase
written as a JSON array (Python's `print(phrase.split())`), a numbered
Markdown list, `<li>` items, bold, backticks, pipes or no-break spaces is
found, and a phrase served as a JSON array is kept. Cost on 1 MiB, in
release (`bench11`, with the code of the module itself): at most 11.3 ms,
on a request made only of BIP39 words, and 10.8 ms on the audit's
hostile text, against a target of 30 ms (the debug test,
`the_cost_of_the_bip39_view_is_measured`: 198 ms for the whole search,
as the audit measured).

**Mutations, on a copy of the final head.** The campaign ran three
times, each on a `git archive` copy, with the reaper's barrier compared
byte for byte before each launch and never mutated, and each mutant
running its one test only.
- On `045984778`, the first build: 24 of 25 caught. The one that lived,
  `A6`, removed the public forms from `public_value`; that check was
  redundant, because `secret()` already leaves public forms out through
  `named_value`, so the mutant was equivalent, and the check was removed.
- The review then corrected the address rule (`15e25d21e`). Its mutants
  were added: the user judged by a known prefix only, the pieces under a
  secret's name judged by a secret's shape, the words exception removed,
  `made_of_words` without its known words, without its segments, and
  neither decoded nor cut on blanks. On that head: 30 of 30 caught.
- The tests of this pass then moved, unchanged, to a module of their own
  (`2fb7f1acd`, the file-size ratchet). On that final head: 30 of 30
  caught (`mutations17.log`).
In all: A1 to A5 for the address and the public forms, E1 to E6 for the
corrected address rule, B1 to B6 for the published markers, C1 to C6 for
the SQLite states and the glued token, D1 to D7 for the BIP39 automaton.
The exemption of the publishable forms under a published name has no
mutant: no secret prefix starts like one of them, so removing it changes
nothing today. A test keeps it true should the list of prefixes grow.

**Verification, exit codes** (`verify13.sh`, final head `2fb7f1acd`,
`TMPDIR=/tmp/srx/c35-p11`). The lib's test binary was copied, and its
sha256 did not change across the series. Every step gave 0: clippy; the
lib suite (2,810 passed); the integration tests; the doc tests; the
oracle; the real jail; real Hermes turns (`secret_turn_tests`, 3 passed,
75 s); the CLI end to end; the real worktree; third-party false
positives (0 files of 24,780); per project; outside git (4 of 3,562,
0.11 %); the 403 corpus; glued roots; documented commands; the
threshold; public settings (0 of 3,562); the cost on five repositories
(the highest 0.41 %); the hostile databases; latency (BIP39 view at most
10.4 ms); iOS and its simulator; i18n; the ratchet; duplicates.

`make verify` failed twice before passing:
- On `15e25d21e` it gave 2: the file-size ratchet, because
  `secret_formats_tests.rs` had reached 2,261 lines. Hence the move to its
  own module.
- On `2fb7f1acd` it gave 2: one test out of this lot,
  `council::evidence::planted_tests::the_council_runs_nothing_the_jail_planted`,
  failed with "a planted command reached the network". That test counts
  any connection to its own loopback port as a call, and another lot's
  tests were running on the machine at the time. It passed in the same
  run's lib suite on the copied binary, and alone 5 times out of 5.
- Rerun on the same head: 0 (vitest 554 files, 6,844 tests; the Rust lib
  2,810 passed).

## Addendum 2026-11-12: secret files, twelfth pass (a secret's name never protects less)

The eleventh audit (8.6/10, gate P3 passed) found the recurring defect
once more: an exemption that fails open. The exemption was "made of
words", given during the eleventh pass for an address's pieces under a
secret's name. Under such a name it left out a 24-letter Slack secret,
`sk_live_` followed by letters, a base64 of letters and `+`, a key in the
user's position, a `?state=` and a passphrase, all of which a neutral name
kept. A secret's name protected less than a neutral one. Its probes
(`essais11/`) are tests now (`the_eleventh_audits_cases`,
`a_glued_token_without_a_prefix_is_rescued`), and its field cases and
glued databases were replayed through the real extractor
(`measures12/fields.log`, `glued.log`).

**The invariant of monotony, tested as a property.** What a neutral name
keeps, a secret's name keeps. What a published name keeps, a neutral name
keeps. A locating name reads exactly as a neutral one. The test
`a_secret_name_never_keeps_less_than_a_neutral_one` checks the three
relations on the 1,235 values of every audit's probes (audits 3 to 11,
`testdata/secret_audit_values.txt`) and on 10,000 values from a
deterministic generator. The generator produces tokens, letters only,
numbers, base64, hex and EVM forms, prefixed tokens, words joined five
ways, phrases, addresses with and without users and passwords, JWTs of
four payloads, emails, connection strings, numbers inside a phrase,
quoted PEMs and a bare `Password=`: 11,235 values, 0 broken. The rules
now hold the invariant by construction:
- `named_value` keeps whatever `unnamed_value` keeps;
- the pieces of a secret's value keep whatever a neutral one's keep;
- `url_piece` begins with the neutral rule;
- a published name's markers are kept only where a neutral name keeps
  them too: its JWT must have a token's shape, its PEM is read as a
  neutral value, and `password=` and `pwd=` are read under every name;
- `secret_shaped` looks for a known prefix before refusing a word in
  lower case (`dapi` and lower case letters is a token).
An exemption that breaks the invariant fails the property; the campaign
holds the mutants.

**D11-1, an address under a secret's name.** `made_of_words` is removed.
- The password of `user:pass@` is kept under any name from four
  characters.
- Under a secret's name, the path, query and fragment whole form one
  kept value when they are not empty nor `/`.
- Each piece (the user, a segment, a parameter's value, the fragment) is
  kept when it has a secret's shape (the neutral rule, hence the
  invariant), when it is a named value holding a digit or a symbol, or
  when it is sixteen characters or more.
- A short word of letters (`hook`, `realms`, `callback`) is not kept
  alone, but the whole path holds it.
- Under a neutral name, every piece, the user included, needs a secret's
  shape.

A value shorter than eight bytes cannot be looked for at all (the
prints' anchor), so a whole path like `/app` is kept but refuses
nothing.

**The locating name.** A name whose last word is one of a closed list,
`URL`, `URI`, `ISSUER`, `ENDPOINT`, `HOST`, `DOMAIN`, `CALLBACK`,
`ORIGIN` (`REDIRECT_URI` and `BASE_URL` end in one), is judged as a
neutral name even when it holds `AUTH` or `TOKEN` (`NEXTAUTH_URL`,
`CARPE_OAUTH_ISSUER`, `AUTH_CALLBACK`, `TOKEN_ENDPOINT`). It stays a
secret's name when it holds a strong word, from a closed list too:
`SECRET`, `PASSWORD`, `PASSWD`, `PWD`, `PRIVATE`, `CREDENTIAL` (as in
`SECRET_URL`). Under the neutral rule, the Slack webhook under
`SLACK_WEBHOOK_URL` stays kept, its 24-character segment having a
secret's shape, letters only included.

What this leaves: a passphrase of words in a path under a locating name
(`INVITE_TOKEN_URL=https://.../join/correct-horse-battery-staple`, the
audit's A4) is a neutral name's value, and words are not a secret's shape
there. Under `INVITE_TOKEN` it is kept, whole and as its piece.

**D11-2, the rescue of a database read in part or refused.** In the
database's printable strings, a token is also cut:
- past each `@` and the domain that follows it (`me@example.com` then the
  token);
- past four header bytes;
both within its first 256 bytes. Each suffix is kept when it has a
secret's shape, with or without a known prefix. A suffix of the token is
enough, since the request is searched for a part of it. The token behind
an account's email (with a cap reached, with a corrupt page, in a
refused base), the token alone behind its record's header and the
gcloud refresh token `1//0g...` behind an email are kept.

**D11-3, the split of an address.** A segment of the path is never cut as
a `k=v`, so a base64 with its `=` stays whole. Its `;` parameters, the
query and the fragment are cut. The authority ends at the first
`/ ? # ;`, and its userinfo at the last `@` within it. Without one there,
a later `@` ends the userinfo when its user (before the first `:`) holds
none of `/ ? # ;`, a `:` precedes it and a host follows it. That is a
password written unencoded with a `/` or a `#`
(`postgres://app:pa/ss9Word@db/app`, `redis://:p#ssW0rd99@cache`). Two
such `@` are a doubt, and the address is then kept whole, failing
closed. An address in a parameter's value (`?next=https%3A...token%3D...`)
has its elements read too.

**D11-4, a JWT under a published name.** It is public only when its
payload decodes to an object whose `role` is exactly `anon`: a closed,
exact exemption that fails closed. A JWT without a role (an API key's,
`NEXT_PUBLIC_PINATA_JWT`), with another role, or whose payload does not
decode is kept, as long as it has a token's shape. `role: anon` beside an
admin claim in `app_metadata` stays public: the rule reads the `role`
the issuer signs, and no more.

**D11-5, corrected.** The eleventh addendum said that under a neutral name
a piece is kept "with a secret's shape (a known prefix, or twenty
characters at the measured entropy and not made of words)". The neutral
rule is `secret_shaped`: a known prefix, or twenty characters at the
entropy, not made of word segments as D8-1 reads them, and not a single
word in lower case. A run of letters in mixed case is kept there, and
that difference made D11-1. It also said "a secret made of words under
any name" was left. That was too narrow: any run of letters was left
under a secret's name, and so were prefixed tokens whose segments are
letters. It also explained three of the four files refused outside git.
The fourth was this pass's own test module, which held the fake
`SMTP_PASS` of the measure's `.env` inside a fake GitHub token. That
fake, and the fake Sentry DSN of the measure (whose key and, since this
pass, whose path are kept under `SENTRY_DSN`), now have values of their
own.

**Measured** (`measures12`, then `verify14`):
- the cost test on five repositories, each under 1 %: CarpeDiem 0.41 %,
  Carpe MCP 0 %, Carpe Reporter 0 %, budget-engine 0 %, this worktree
  0.19 %;
- outside git, 0 of 3,562 files (4 at the eleventh pass);
- public settings 0 of 3,563;
- third-party false positives 2 of 27,829 files;
- the BIP39 view at most 13.8 ms on 1 MiB in release.
Of the audit's 30 field cases, the only one that keeps nothing it kept
before is A4, the passphrase under a locating name, as written above.
Under a secret's name, a whole path short enough to be useless
(`/app`) is kept and refuses nothing.

**Mutations, on a copy of the final head.** 45 mutants (`mutate18.py`)
ran on a copy of `cf6de33a0`, with the reaper's barrier compared byte for
byte before each launch and never mutated, and each mutant running its
one test only. 42 of 45 were caught. Three lived:
- `A3` mutated the branch of a query's pieces without `=`, since the
  path's segments now have a loop of their own. It was retargeted to that
  loop, and `A3b` was added for the query branch.
- `J2` (a JWT of role `anon` kept) ran a test that holds no `anon`
  JWT, and was retargeted to the markers' test.
- `M1` (the pieces of a secret's address losing the neutral rule) broke
  the invariant only for a short prefixed token of letters (`AKIA` and
  eight capitals) in a path, which the generator never made. The
  generator makes one now (`4c8f8e5d1`).
On a copy of that final head, the mutants the change could reach were
replayed (`M1` to `M4`, `M6`, `M7`, `K1`, `A3`, `A3b`, `J2`): 10 of 10
caught (`mutations19.log`). In all, 46 mutants are caught:
- the earlier passes' guards, still valid;
- the invariant (`M1` to `M8`, `K1`);
- the address (`U1` to `U5`);
- the split (`S1` to `S4`);
- the rescue (`G1` to `G3`);
- the JWT (`J1`, `J2`, `B5`).

**Verification, exit codes** (`verify14.sh`, final head `4c8f8e5d1`,
`TMPDIR=/tmp/srx/c35-p12`; the lib's test binary copied, sha256
unchanged across the series). Every step gave 0:
- clippy;
- the lib suite (2,815 passed), the integration tests, the doc tests;
- the invariant (11,235 values, 0 broken);
- the oracle, the real jail;
- real Hermes turns (`secret_turn_tests`, 3 passed, 84 s);
- the CLI end to end, the real worktree, the third-party false
  positives;
- per project, outside git, the 403 corpus, glued roots, documented
  commands;
- the threshold, public settings, the cost on five repositories, the
  hostile databases;
- latency, iOS and its simulator, i18n, the ratchet, duplicates;
- `make verify`: 0 on its first run (vitest 554 files, 6,844 tests).

## Addendum 2026-11-13: secret files, thirteenth pass (one cut of a value, the name only picks)

The twelfth audit (8.4/10, gate P3 passed with two reserves) found that the
invariant of monotony was tested, not structural. Two splitters,
`password_params` and `address_parts`, cut the same value at different
places depending on the path taken, so on the name: a JDBC password
holding a `/` was kept under a published name and lost under
`SPRING_DATASOURCE_URL`. The property looked at four names and the `.env`
format only, its corpus missed eight of audit 11's thirty values, and two
of the auditor's mutants (X1, X3) lived. A nested address of 16 KiB also
overflowed a 2 MiB stack and took the app down (D12-1). Its probes
(`essais12/`) are tests now (`the_twelfth_audits_probes` and the tests
named below).

**What is structural, D12-3.** A value is cut once, by its form alone,
under every name:
- an address by `url_pieces`: user, password, the path, query and
  fragment whole, the path's segments, its `;k=v` parameters (read
  before the cut at `/`, so `;password=Hunt3r/2024` gives `Hunt3r/2024`),
  the query and fragment's pieces, and the addresses nested in a
  parameter;
- any other value by `pairs` (a connection string, one `k=v` alone
  included);
- an inline map by its pairs.

`password_params`, the second splitter, is gone. The published reading
uses the same cut, so the passwords it keeps are pieces of that cut.
A name's class (neutral, weak locating, secret, published) only chooses
which pieces are kept: a published name the markers, a neutral one the
pieces with a secret's shape, a weak locating one those and V3's, a
secret's one those and the named rule's, the path whole included. Each
class's rule begins with the neutral rule, and the published markers
are a part of it, so a class keeps everything the classes before it
keep: that ordering is in `url_piece`, `named_value` and
`published_secret`, and the cut, being one function of the value, cannot
differ between them. The JDBC password with a `/` is kept under
`SPRING_DATASOURCE_URL`, `DB_CONN`, a neutral name and a published name
alike (`one_cut_gives_the_same_pieces_under_every_name`).

**What is only tested, D12-2.** The property
`the_invariant_holds_over_every_class_and_format` checks the ordering on
real reading, not on the rule's text:
- every class with several names: six neutral or plainly locating, six
  weak locating, ten secret (weak and strong words, strong locating),
  and a published name per prefix;
- five formats: `.env`, its `export` line, JSON, YAML and TOML;
- within a class every name keeps the same; published ⊆ neutral ⊆ weak
  locating ⊆ secret.

It runs on two sets of values:
- the corpus (`testdata/secret_audit_values.txt`), every name and every
  format. It is built by running audit 11's script for its thirty cases
  and by reading audit 12's 52 values from its probe (its JWTs
  recomputed). Both are kept by id, and a test checks every id is there.
  It also holds the 1,235 literals of audits 3 to 10;
- 10,000 generated values, a name of each class and a format in turn. The
  generator now also makes a token as the user, a path's `;password=`,
  a password with `/ # @`, an `@` in the path after a port and addresses
  nested one to three deep.

239,696 comparisons, 0 broken. The audit's own probe, with its names and
its four formats (`.aws/credentials` for INI), is asserted too.

**D12-1, nesting bounded.**
- Addresses nested in a parameter are read two levels deep. A third keeps
  the value whole, failing closed.
- Nested readings (a pair whose value is an inline map whose value
  is...) stop at eight levels, and past that the value is kept whole.
- Each level is read once, so the cost is linear: 4.7, 18.9 and 76.6 ms
  for 16, 64 and 256 KiB, on a 2 MiB thread (debug).
- 256 KiB of nested inline maps no longer overflows either
  (`nested_addresses_are_bounded`).
- The other loops of the extractor are bounded by the value's length or
  by the parsers' own limits (`serde_json`'s depth of 128).

**D11-4 exact.** Under a published name a JWT is public only when its
payload has one `role` key, as written, whose value is exactly `anon`.
`"anon "`, `" anon"`, `"ANON"`, a key `ROLE`, two `role` keys in either
order, a nested `role` beside a top `anon` (the eleventh audit's C4,
public until now) and a role that is not a string are all kept
(`only_an_exact_anon_role_is_public`).

**A4, V3.** Under a locating name holding a weak secret's word
(`INVITE_TOKEN_URL`), a piece is kept when it has a digit or is sixteen
characters or more. The piece must be eight characters or more, since a
shorter value is never looked for, and it must not be public by its
shape (a host, a public OAuth client). There is no symbol branch and no
whole path, and the neutral rule still applies first. A4's passphrase,
`Ab12Cd34Ef` and the Slack segment are kept. Measured on five
repositories (`public_addresses_under_locating_names_cost_under_one_percent`),
the audit's thirteen public addresses under such names, served outside
them, refuse 0 files in each.

**D12-4.** Under a secret's name, the symbol branch no longer keeps
words in lower case joined by `-` or `_` (`x-access-token`), and only that
branch changed: `GIT_CREDENTIALS` keeps the token, not the login. Of the
tracked files that cite `x-access-token` (6 in this worktree, 2 in Carpe
Reporter), none is refused (`a_login_of_words_refuses_no_file`).

**D12-5.** An `@` after the authority's first `/ ? # ;`, with a `:` in the
authority, is a doubt. A password written with a `/` or a `#` and an `@`
in the path after a port look the same. The address is then kept whole;
each such reading's password is a piece; the path is read as if there
were no user, so a token in it stands alone; and the host is never a
piece (`an_at_in_the_path_after_a_port_is_a_doubt`).

**X5, equivalent.** The auditor's X5 leaves a blank-cut piece holding an
`@` out of the neutral branch under a secret's name. A piece a neutral
name keeps has a secret's shape, so it has at least eight characters.
It is not a public form, and a piece with an `@` is never a trivial form
(a boolean, a number, a scheme). The named rule's other branch (eight
characters, not trivial, not public) therefore keeps it already, and the
mutant changes nothing. The implication is checked over 2,351 such
pieces of the corpus and the generated values
(`a_piece_with_an_at_kept_by_a_neutral_name_is_kept_by_the_named_rule`).

**D12-6, corrected.** The twelfth addendum said the corpus held every
probe of audits 3 to 11 and that the invariant held "by construction".
Eight of audit 11's values were missing, and two splitters broke the
construction. Both are corrected above. It also said a nested address
"has its elements read too" without a bound; the bound is two levels.
`secret_formats.rs` passed the file-size ceiling with this pass: the BIP39
automaton moved, unchanged, to `secret_bip39.rs`.

**Mutations, on a copy of the head.** 48 mutants (`mutate20.py`, two
build jobs) ran in five batches on a copy of `33c59fb39`. Before each
batch the disk was checked (15 GiB at least, never below 15.3), the
reaper's barrier was compared byte for byte before each launch and never
mutated, and each mutant ran its one test only. They are:
- the auditor's X1, X3 and X5;
- the bound (`N1`, `N2`) and the cut (`C1`, `C2`);
- V3 (`V1` to `V3`), the login (`L1`), the doubt (`W1`, `W2`) and the
  exact JWT (`J1`, `J2`);
- the invariant (`M1` to `M8`, `K1`);
- the earlier passes' guards still valid (the published markers, SQLite,
  the BIP39 automaton, the rescue).

45 of 48 were caught; three lived:
- `M2` ran the twelfth pass's property, which this pass replaced; it was
  retargeted to the new one.
- `N2` (the bound on nested readings lifted) showed that the test's
  inline maps never closed, so they were never read as maps. The test now
  closes them and checks that past eight readings the value is kept whole
  and the token is never reached alone (`3d911b242`).
- `X5` is equivalent, as shown above.

On a copy of the final head `3d911b242`, `M2`, `N1` and `N2` were caught
and `X5` lived again (`mutations21.log`). X1 and X3 are caught. In all,
47 of 48 are caught, and the 48th is equivalent.

**Verification, exit codes** (`verify15.sh`, final head `3d911b242`,
`TMPDIR=/tmp/srx/c35-p13`, two build jobs; the lib's test binary copied,
sha256 unchanged across the series). Every step gave 0:
- clippy;
- the lib suite (2,824 passed), the integration tests, the doc tests;
- the invariant (239,696 comparisons, 0 broken);
- the oracle, the real jail;
- real Hermes turns (`secret_turn_tests`, 3 passed, 72 s);
- the CLI end to end, the real worktree;
- third-party false positives (2 of 27,829 files);
- per project, outside git (0 of 3,564), the 403 corpus, glued roots,
  documented commands, the threshold, public settings;
- the cost on five repositories (the highest 0.41 %) and V3's cost (0 in
  each);
- the login (0 of 9 files that cite it), the hostile databases;
- latency (BIP39 view at most 10.2 ms on 1 MiB);
- iOS and its simulator, i18n, the ratchet, duplicates;
- `make verify`: 0 on its first run (vitest 554 files, 6,844 tests; the
  Rust lib 2,824).

## Addendum 2026-11-13: secret files, fourteenth pass (both readings of an ambiguity, tokens at the bounds)

The thirteenth audit (8.9/10, gate P3 passed) found the invariant
structural, and five narrower defects:
- a regression of the pass: the path's `;` parameters were read one way
  only;
- a property blind to an exemption by a parameter's name;
- the bounds kept the whole, not the token;
- a `role` duplicated through an escape;
- V3's exemption was wider than its list.

Its probes (`essais13/`) are tests now, and its mutants Y1 to Y5 are in
the campaign.

**D13-1, both readings kept.** A path's `;k=v` is ambiguous. A URI's
parameter ends at the next `/` (`/api;jsessionid=X/hooks/<token>`); a JDBC
string's ends at the next `;` (`;password=Hunt3r/2024`). Both readings are
kept, their union, failing closed:
- each segment of the path cut at `/` stands alone, its part before `;` a
  piece and its `;k=v` up to the `/` a parameter;
- everything after the path's first `;`, cut at `;` only, gives
  parameters too.
The token after `;jsessionid=`, `;v=2` or `;b` is kept alone under every
name but a published one (a bare token is no marker there), and
`a;password=Hunt3r2024/b` keeps `Hunt3r2024` and `Hunt3r2024/b`
(`a_paths_parameters_are_read_both_ways`). The cut is still one function
of the value, so the invariant is untouched (240,302 comparisons,
0 broken), and the cost is unchanged.

**D13-2, the property sees a parameter's name.** The generator now names
the parameters of the query, of a path's `;` and of the fragment, and the
keys of an inline map, from:
- secret words (`token`, `sig`, `code`, `access_token`);
- OAuth's and the web's public names (`scope`, `nonce`, `state`,
  `redirect_uri`, `redirect`, `client_id`, `response_type`,
  `code_challenge`, `utm_*`, `page`, `lang`, `prompt`, `audience`);
- any word and BIP39 words.

Each holds a token, a word, a short token or a nested address with a
`sig`. Users vary too: a word, a login (`x-access-token`, `oauth2`), or
letters; and so do a path's segments: a word, a token, or a token with an
extension. The keys of a JSON object nested in a value are not a
position: a value is a string, and a nested object's keys are read as
fields of their own, by their own names, which no outer class can exempt.
The auditor's Y5 (OAuth's parameters public under a secret's name) and
Y4 (nothing kept past the reading bound) are in the campaign below.

**D13-3, tokens at the bounds.** Past two nested addresses, or eight
nested readings, the value whole is kept as before. A flat, linear scan
then keeps its tokens alone:
- the value is decoded from its percent escapes at most four times;
- it is cut on whatever is not a token's character;
- each piece is judged by the neutral rule, or by the published markers
  under a published name.

A token three addresses deep, or nine inline maps deep, is kept alone
(`nested_addresses_are_bounded`). Nesting stays linear: 17.5, 70 and
278 ms for 16, 64 and 256 KiB in debug.

**D13-4, the role read after its escapes.** The payload is read by a
`serde` visitor that decodes keys (`"role"` is `role`) and fails on a
second `role` at its top. The token is public only when that reader finds
exactly one `role`, whose value is exactly `anon`, no trailing content,
and no object nested in the payload holds a `role` key. The word `role`
inside a value no longer counts, since it is no key
(`the_role_is_read_after_its_escapes`).

**D13-5, V3's exemption exact.** Under a weak locating name, the extra
branch now leaves out only the closed list of exact public forms
(`named_value` leaves out `public_form`) and a Google OAuth client written
exactly `<digits>-<lower case letters and digits>.apps.googleusercontent.com`.
A host's or an email's generic shape placed in a path, a query or a
fragment is no exemption, so `k3j9x2m1q8.json` and `a1b2c3d4@e5f6.io` are
kept under `INVITE_TOKEN_URL`. The authority's host is never a piece, as
before. V3's cost on five repositories is still 0 in each.

**D13-6, said exactly.**
- The inline map (`{ k = v, ... }`) has a cut of its own: its inner text
  split on `,`, `;` and line breaks, each `k=v` read as a field by its own
  name. It is the same under every outer name; a published name does not
  read it, which keeps less.
- On the `role` keys, see D13-4: the thirteenth addendum's "two `role`
  keys in either order" was false through an escape, and is true now.
- The third-party false positives "2 of 27,829" are two built files under
  CarpeDiem's `frontend/.next` that hold `/456`. That is the path whole of
  the measure's fake Sentry DSN, kept under `SENTRY_DSN`, and it is four
  bytes long, under the eight a print needs, so it refuses nothing.
- The values kept are deduplicated through a hash index, linearly.
  256 KiB of distinct pairs is read in 125 ms in debug (33 ms for
  64 KiB); it took 723 ms with the earlier quadratic search. What remains
  is each value's judgment, about 15 microseconds per value in debug
  (decoding, entropy, word segments, public forms), the same for every
  value. 100 ms was not reached without reshaping those rules, and the
  file served is capped at 256 KiB.
- `secret_formats.rs` passed the file-size ceiling again with this pass
  (2,032 lines); the JWT's role reader moved, unchanged, to
  `secret_jwt.rs`.

**Mutations, on a copy of the head.** 61 mutants (`mutate22.py`, two
build jobs) ran in seven batches on a copy of `ff5947064`. Before each
batch the disk was checked (at least 15 GiB, never under 22.9), the
reaper's barrier was compared byte for byte before each launch and never
mutated, and each mutant ran its one test only. They are:
- the auditor's Y1 to Y5 and X1, X3, X5;
- this pass's guards: both readings (`R1` to `R3`), tokens at the bounds
  (`F1` to `F3`), the role reader (`J1` to `J4`), V3's exact exemption
  (`V2`, `V4`, `V3`), the index (`H1`);
- the earlier passes' guards still valid.

59 were caught. Two lived:
- `X5` is equivalent, as the thirteenth addendum shows.
- `H1` (the index never filled) ran a test whose JDBC password held a
  `/`, so the two readings gave two values and nothing was added twice.
  The test's password has no `/` now, and it must be listed once
  (`e671a8b40`).

On a copy of `e671a8b40`, `H1` was caught. The role reader then moved
(`20d6dd111`), and on a copy of that final head the mutants it could reach
(`X3`, `J1` to `J4`, `F1`, `F2`, `Y4`) were caught, 8 of 8, with `X5`
equivalent again (`mutations24.log`). Y4 and Y5 are caught. In all, 60 of
61 are caught, and the 61st is equivalent.

**Verification, exit codes** (`verify16.sh`, final head `20d6dd111`,
`TMPDIR=/tmp/srx/c35-p14`, two build jobs; the lib's test binary copied,
sha256 unchanged across the series). Every step gave 0:
- clippy;
- the lib suite (2,828 passed), the integration tests, the doc tests;
- the invariant (240,302 comparisons, 0 broken);
- the oracle, the real jail;
- real Hermes turns (`secret_turn_tests`, 3 passed, 77 s);
- the CLI end to end, the real worktree;
- third-party false positives (2 of 27,829, explained above);
- per project, outside git (0 of 3,565), the 403 corpus, glued roots,
  documented commands, the threshold, public settings;
- the cost on five repositories (the highest 0.41 %) and V3's (0 in
  each), the login (0 of 9);
- the hostile databases, latency (BIP39 view at most 10.4 ms on 1 MiB);
- iOS and its simulator, i18n, the ratchet, duplicates;
- `make verify` (vitest 554 files, 6,844 tests).

A first run on `e671a8b40` gave 101 for clippy (two helpers only the tests
use, two redundant closures) and 2 for `make verify` (the file-size
ratchet). Both are fixed in `20d6dd111`.

## Addendum 2026-11-14: secret files, fifteenth pass (every position named, by construction)

The fourteenth audit (9.0/10, gate P3 passed) named the cause that brings
a defect back from audit to audit: the property's generator covered the
positions of a value one by one, by hand, and each audit found one more.
First a query's parameter, then a path's `;`, an inline map's key, a `k=v`
pair outside an address, and a JSON object inside a value. Its probes
(`essais14/`) are tests now, and its mutants Z1 to Z4 are in the
campaign.

**The positions, a closed list the compiler holds.** `secret_pieces.rs`
holds the one cut of a value and the one decision on a piece.
- `value_pieces(value)` takes the value alone, no name and no class, as
  its signature shows. It labels each piece it gives with a `PieceKind`:
  - the value whole, a line, a piece cut on blanks, a recovery phrase;
  - an address's user, password, host, its path, query and fragment
    whole, a path segment, a path's `;` parameter, a query's and a
    fragment's value and keyless part, a parameter's key, an address in
    doubt;
  - a pair's key and value outside an address, an inline map's entry, a
    JSON object's field inside a value;
  - at a bound, the value whole and its tokens.
- One decision, `keeps(class, piece)`, is `neutral(piece) ||
  extra(class, piece)` for a neutral, weak locating or secret name, and
  `neutral(piece) && marker(piece)` for a published one. `neutral` reads
  the piece alone (its kind, text, key, and whether it sits in a PEM).
- An inner field's pieces (a pair's, a map entry's, a JSON field's) are
  judged with the class of their own key. Under a published name they are
  judged as a published name's: of a connection string, its password
  only.
- `PieceKind::ALL` is written by the same macro as the enum, so no
  position can be missing from it.
- The property's values come from `at_position(kind, n)`, a `match` on
  every position without a wildcard. A position added to the enum without
  a generated value does not compile.
- `every_position_is_generated` checks that every position appears in the
  pieces the generated values give: the coverage is measured, not assumed.

**What the compiler and the coverage test guarantee.** No position the cut
can give is left out of the property's values, and no cut depends on a
name. Under these, the invariant (published ⊆ neutral ⊆ weak locating ⊆
secret, and every name of a class keeps the same) is structural for the
decision's shape: `neutral` comes first in every class, and a published
name's `marker` is a part of it. It is checked on 15,697 values: 200 a
position, 10,000 generated otherwise, and the audits' corpus. That makes
265,802 comparisons, 0 broken.

**What remains only tested.** Whether a position's generated values hold
the content an exemption would need: a token, a key a rule names, a shape
near a public form. It is not proven. The generator draws its names from
a list of secret words, OAuth's and the web's public names, a connection
string's public keys (`Server`, `Host`, `Data Source`, `Database`,
`Application Name`, `User Id`), `private_key_id`, any word and BIP39
words. It draws four shapes of token: base62, a standard base64 with `+`,
`/` and padding, letters only, and a JWT. The file readers (a JSON file,
YAML, TOML, INI, `.npmrc`, `.netrc`...) are not positions: they give
fields, each read as its name says.

**D14-1, a JSON object inside a value.** A value written as a JSON object
or array (in a `.env`, YAML, TOML, or a JSON string) is read field by
field. Each string field is an inner field of its own key, and nested
objects go one level deeper, within the bound of eight readings. The
password and the `private_key_id` of a service account's JSON are kept
alone under any name but a published one, compact or spaced. Under a
published name, the password, a marker, is kept, and the key id is not
(`a_json_object_in_a_value_is_read_field_by_field`). The fourteenth
addendum said these keys were "read as fields of their own": that was
false, and it is true now.

**D14-2, a part without a name.** A query's or a fragment's part is also
judged by its key (`?<token>=1`). When its value is empty or only `=`
(`?<base64>==`), it is also judged whole; a part without `=` always was.
Nothing is lost under a neutral name (`a_part_without_a_name_is_judged_whole`).

**D14-4, the bound's scan.** It keeps the union of three readings: the
maximal runs of `[A-Za-z0-9+/=._~-]` (a standard base64 and a JWT whole),
the token after a run's last key (`k=q=<token>`, its padding kept), and
the runs cut at `/`, `=` and `.`. The characters are pinned by a test, and
a standard base64 and a JWT three addresses or nine maps deep are kept
alone (`the_flat_scan_keeps_a_base64_and_a_jwt_whole`).

**D14-5, the cost.** An origin lists at most sixteen keys
(`MAX_ORIGIN_KEYS`). A value repeated under more names keeps its first
sixteen, and "already readable" can then leave it out only beside one of
those, which fails closed. Measured in release (`the_reading_cost_measured`,
on a loaded machine):

| Case | 256 KiB | 1 MiB |
|---|---|---|
| distinct pairs | 13.9 ms | 51.6 ms |
| one value repeated under distinct keys (64.5 ms at the audit) | 11.7 ms | 47.2 ms |
| distinct lines | 9.6 ms | 38.7 ms |

Every case is linear. The fourteenth addendum's "deduplicated linearly"
held for distinct values only; it holds for every case now.

**Mutations.** Sixty-six mutants ran on a copy of `eef96db77`, the
fourteenth audit's Z1 to Z4 among them, and the barrier was compared
before each launch. Fifty-six were proven at once, among them Z1 (a
connection string's public keys left out under a secret's name), Z2 (the
scan cut on dots), a position exempted under a secret's name for three
kinds, and a position's arm removed from the generator, which does not
compile. Ten were not, and were treated:
- C1 to C6, the SQLite reader's, ran a wrong test: the campaign's script
  named two tests by one constant. Renamed, all six are proven.
- M2 and K1 change the neutral rule under every name at once, so the
  invariant, which compares names, cannot see them. A direct test pins
  them (`the_neutral_rule_alone_is_pinned`): both proven.
- Z4 leaves out a quoted piece under a secret's name. The generator gave
  no quoted password; it does now, one time in three, and Z4 is proven.
- Z3 removes the role reader's check for content after the object. It is
  equivalent: the second full reading, which looks for a deeper `role`,
  refuses trailing content too, and the check stays as the first reader's
  own guard.

Replayed on a copy of `d9bde2ae0`: nine of ten proven, Z3 the
equivalent one (`mutations26.log`). The final head `1492bfde3` changes
after it only what clippy asked: `PieceKind::ALL` compiled with the tests
that read it, and two modulos written as `is_multiple_of`.

**Verification.** The thirty-one steps of the final head's verification
exit 0 (`exit15.log`): the build, clippy, the library's 2,836 tests run on
a copy of their binary whose hash held, the integration and doc tests, the
invariant, the jail, three real Hermes turns with a secret, the CLI's
rules, the measures on the five repositories (CarpeDiem 0.41 %, Sub Rosa
0.19 %, the others 0), the hostile inputs, the latency (the worst BIP39
view 10.5 ms for 1 MiB, the target 30), iOS and its simulator, the
catalogs, the size ratchet, and `make verify`.

## Addendum 2026-11-14: secret files, sixteenth pass (an inner key's class, a JSON that does not parse)

The fifteenth audit (9.3/10, gate P3 passed) confirmed the closure by
construction and named what it leaves: the order of classes was checked
over the outer name only, and a JSON inside a value failed open when it did
not parse.

**D15-2, the order over an inner key.** An inner field's pieces (a pair's
value, a map's entry, a JSON object's field) are judged with the class of
their own key, so the order of classes must hold over that key too. The
property `the_order_holds_over_an_inner_fields_key` writes 90 values (four
a position, and a few tokens) in a pair, an inline map, a JSON object and
a nested one, under a neutral and a secret outer name, and gives the inner
key a name of each class (published, neutral, weak locating, secret, three
to ten names a class, their classes asserted first), and a key that is no
name of each class but published (D15-6 below). What a key keeps, a key
of the next class keeps too, and a key that is no name keeps what a clean
key of its class keeps: 136,800 comparisons, 0 broken. What holds the
key's own text, as written or as its words, is left out: it differs with
the key, not with its class. It found two causes, fixed:
- An inline map and the pairs read a JSON object's `"key": "a==b"` as an
  entry named by the text before `=`, whose words gave it a class. A JSON
  that parses is no longer read as a map or as pairs: its `=` sit inside
  its strings.
- A JSON whose keys are BIP39 words (`{"outer": {"session_token": <12
  words>}}`) read whole as a phrase of fifteen and stopped there. A JSON
  is now read on past its phrase, so the field's phrase stays a piece.
  Other values still stop at their phrase: reading on would keep a line
  of twelve words of a phrase of twenty-four, which the BIP39 view pins
  as no echo. A pair whose key's words lengthen a phrase is the limit
  left: the property's keys are no BIP39 words.

**D15-1, a JSON that does not parse fails closed.** A value that looks like
JSON (an object or an array, also written as a JSON string or escaped) is
read three ways, their union:
- parsed, field by field, as before (D14-1);
- flat: an automaton without recursion reads each `"key": "value"` (and
  `"key": <number>`) as that key's field, and a string after no key as a
  field without one. A truncated text, a trailing comma, a depth past the
  bound or the parser's, read the same. Every duplicate key is kept, not
  the parser's last. A text escaped once or twice more is read again
  unescaped, three passes at most, so linear;
- when it does not parse, the bound's flat scan too, and the value whole.

A short password (`Hunt3r2024`) stays kept alone, truncated, with a
trailing comma, escaped twice, nine and 130 levels deep, and both values
of a key written twice, under a neutral, a secret and a published name
(`a_json_that_does_not_parse_fails_closed`, the audit's cases). A
`[section]` or `[::1]:8443` gives no field.

**D15-3, the neutral rule at every position.** `neutral_sample(kind, n)`
writes, by a `match` without a wildcard, a value whose piece at that
position holds one of five tokens. `the_neutral_rule_holds_at_every_position`
checks over `PieceKind::ALL` that the decision keeps that piece under a
neutral name, a host and an address's tail excepted, and that the file's
reading keeps it.

**D15-4, the database's glued pieces.** The suffixes the SQLite rescue cuts
(past an email, past a record's header bytes) are now `PieceKind::Glued`
pieces, judged by `keeps` under a secret's class; the neutral rule keeps
them as before, and no extra applies. The coverage test counts them.

**D15-6, a key that is no name (the pilot's point 6, from a security
review).** A pair's or a map's key with a `/`, a `:` or an `@`
(`aws/secret_key=`, `db:password=`, `smtp@pass=`) was left out of the
pairs, or lost to the outer name's class in a map: it protected less than
a clean key, an opening. Such a key is kept on its piece now, and the
piece is judged under the stricter of the outer name's class and the
key's own (its edges' punctuation left out, so `{ REACT_APP_TOKEN` stays
a published name's). Under a published outer name its pieces are a
published name's, as a clean key's are. A key with a blank or a dot was
already a name. `a_rough_key_protects_as_a_clean_key` keeps a short
password under all five, in a pair and in a map, under a neutral name.
Reading every pair made a map read twice a level (as a map and as pairs
whose key is `{k`), which cost 2^8 at the bound (the suite went from 30
seconds to five minutes): a map is now read as a map only, one reading a
level, linear again.

**What the compiler and the tests guarantee, now.** The positions are a
closed list; the generator, the neutral samples and the four functions of
the decision `match` on it without a wildcard. The order of classes is
structural over the outer name (pass 15) and tested over the inner key
(this pass). Still only tested: whether a generated value holds what an
exemption would need, as the fifteenth addendum says.

**Mutations.** One targeted campaign, on copies, the barrier compared
before each launch. On `66dc5edba`, thirteen of thirteen proven: the
fifteenth audit's W1 (a cut outside `PieceKind`), W2a to W2d (the neutral
rule off at one position, W2b the audit's survivor, now killed by
`the_neutral_rule_holds_at_every_position`) and W3 (a weak locating inner
key keeping only its extra, killed by the inner key property); for D15-1,
no flat reading, one unescape less, no flat scan when it does not parse,
and a key written twice keeping the last; for D15-4, a glued piece out of
the neutral rule; and a position without a neutral sample, which does not
compile. On the final head `8fe8a251b`, four of four proven: the pilot's
point 6 mutant (a key that is no name back to the outer class, without its
key), killed by the direct test and by the property; W3 again; and a JSON
that parses read as a map and pairs too (`mutations27.log`,
`mutations28.log`).

**Verification.** The thirty-one steps of the final head's verification
exit 0 (`exit16.log`): the build, clippy, the library's tests on a copy
of their binary whose hash held, the integration and doc tests, the
invariant (15,897 values, 267,002 comparisons, 0 broken), the jail, three
real Hermes turns with a secret, the CLI's rules, the five repositories
(CarpeDiem 0.41 %, Sub Rosa 0.19 %, the others 0), the hostile inputs,
the latency (the worst BIP39 view 11.2 ms for 1 MiB, the target 30), iOS
and its simulator, the catalogs, the size ratchet, and `make verify`.

## Addendum 2026-11-14: `.git` is read-only under the jail (lot C2.5, F11 closed)

The rules audit (F11) found that the jail granted the working folder with
its `.git`: a program the rules let run without asking (`make`,
`python3 x.py`, `./build.sh`) could write `.git/hooks` or `.git/config`,
which the person's own git later runs outside the jail. The rules' floor
"`.git` is protected" held only for the commands the engine reads.

**Decision.** In Sandboxed mode, every `.git` under the working folder is
read-only to the agent: the top one, nested repositories' and a worktree's
`.git` file, whatever the case of its name. The Seatbelt profile
(`hermes_bridge/sandbox_profile.rs`) denies every write to
`^<folder>/(.+/)?.git(/.*)?$`, after every grant, so none of them spans it.
Only the app's own git, outside the jail, writes there (the review, the
timeline, and the git panel of lot C5). An agent in Sandboxed mode can no
longer commit, stash or init a repository in the project; it is told so by
the refusal, and the person commits.

**Proof under the real jail.** `sandbox_profile_git_tests.rs` runs each way
through with `sandbox-exec` and the app's profile, and compares every byte
of the three git folders before and after: appending to `.git/config`, a
new hook, `.GIT/hooks` by case, renaming or removing `.git`, renaming a
file in it, a nested repository's hooks, rewriting a worktree's `.git`
file, a symbolic link to `.git`, a hard link to `.git/config` written
through, a parent folder renamed then written, a new `.git`. All are
refused, and the rest of the project (`.gitignore`, `.github/`, `x.git`)
stays writable. The tests start only shells of their own and signal
nothing (`jail-safety.md` does not apply to them beyond its `cmp` of the
reaper's barrier, which the mutation run checks).

**Limits.** Unrestricted mode has no jail, so no such floor: the rules'
protection of `.git` is all there is, as before. A bare repository kept
elsewhere in the folder under another name (`project.git/`) is not a
`.git` and stays writable; nothing runs its hooks unless the person points
git at it.

## Addendum 2026-11-14: the person's terminal opens on trust; Plan fails closed

Two security reviews of lots C2.4 to C2.6 found five ways the surface
failed open. Each is closed at its cause.

**The person's terminal is a way out of the jail.** It runs their login
shell in the folder the jailed agent writes, and a profile runs what the
folder holds on entering it: direnv's `.envrc`, a prompt calling
`git status`, which reads `.git/config` and may start `core.fsmonitor` or
`core.hooksPath`, `.git/hooks/*`. What the agent planted would run as the
person, outside the jail.
- The terminal opens only for a project the person trusts, its print
  unchanged since (project trust, lot C3.2), through one gate,
  `may_open_terminal`. Until C3.2 is merged it refuses, and the window
  says "The terminal opens once you trust this project."
- In the terminal, `GIT_CONFIG_COUNT`/`KEY_n`/`VALUE_n` force
  `core.fsmonitor=false`, after the person's own; their hooks are not
  touched beyond.
- **What project trust must list** (carried to C3.2): next to the
  project's commands, agents, hooks and MCP servers, `.envrc` (and other
  files a shell runs on entering a folder) and the git keys that start a
  program: `core.fsmonitor`, `core.hooksPath`, `core.sshCommand`,
  `core.editor`, `core.pager`, `diff.*.textconv`, `filter.*.clean` and
  `smudge`, `credential.helper`, and `.git/hooks/*`.
- Its output goes to the window that opened it, on a channel of its own,
  never to every window; only the main window opens one, and only the
  window that opened a terminal may type into it, resize it or close it.

**Plan fails closed.** A mode the code service does not know, or cannot
read, is Plan, never Build; the service learns each run's mode from its
row when the run is created or followed again, so a run in Plan stays in
Plan across a restart. Plan's tools are a closed list: the reads,
`write_file` on the plan, and `patch` replacing text in the plan alone (a
V4A body, a patch the plugin did not describe, or a write whose path
cannot be read, is refused). The service answers Plan before anything else,
before it asks whether the runtime may act on the run, and refuses a
question for the mode alone from a runtime that may not. The plugin now
asks about every tool, file writes with no path read included, a tool no
rule speaks about for the mode alone, and keeps the last mode it heard,
with its coordinates, across a reload of the plugin. It lets a call go on
only on an answer that says the run's mode and, in Plan or Auto, an
explicit allow; an ask, an unknown action, an answer without a mode, and
the service's silence are refused, unless the session was last heard in
Build (then silence is handled as before: a command asked, a file tool on). The plan is the plan by its real
path only: neither `.subrosa` nor `plan.md` may be a link. The agent's own
`write_file` opens the file (no managed patch adds `O_NOFOLLOW` to it): a
link made between the gate and the write would need a tool Plan refuses,
or a background process left from Build; in Sandboxed mode the jail
bounds that write to the project, `.git` excluded.

**The viewer saves no file through a link.** A path is refused when any
step of it is a link, and the `.git` and secret checks run on the path as
given and as resolved; the file is read with `O_NOFOLLOW`, written to a
new file of its own, looked at once more, then renamed in place.

## Addendum 2026-11-14: a bare repository anywhere, and the mode for the runs the app follows (audit P2)

An audit of P2 found that the previous addendum closed `.git` and left git
itself open, that its silence rule blocked every conversation, and that Plan
could neither be started nor approved safely.

**A repository needs no `.git`.** Git takes any folder holding `HEAD`,
`objects/` and `refs/` for a bare repository, and runs what its `config`
names (`core.fsmonitor` first, on a mere `git status`). Keeping `.git`
read-only under the jail did not stop the agent from writing `meta/HEAD`,
`meta/objects/`, `meta/refs/` and a `meta/config` naming a program: the
person's prompt, entering `meta/` in their terminal, ran it as them. What
changes:
- The person's terminal starts from a closed list of variables (`HOME`,
  `USER`, `LOGNAME`, `SHELL`, `LANG`, `LC_*`, `TMPDIR`, `TERM`, the system
  `PATH`), nothing else of the app's environment, and git's command-line
  scope forces `safe.bareRepository=explicit` and `core.fsmonitor=false`
  there (`GIT_CONFIG_*`): a bare repository is used only when named.
- Every git the app runs carries the same two keys; the jailed git also
  stops looking for a repository above the project
  (`GIT_CEILING_DIRECTORIES`), and the review's and the timeline's gits
  always name their `GIT_DIR`.
- The jail refuses a file named `HEAD`, in any case, written or renamed
  to, in the project and its folders, where the person runs git. Seatbelt
  matches one path at a time and cannot say "a `HEAD` next to an
  `objects/`", so the rule is the name alone. This refusal and the `.git`
  one are written after the last write grant of the profile: in SBPL the
  later rule wins, and the state folders are reopened after the write jail,
  so a refusal written before them did not hold there (a review of this
  pass found it; the `.git` refusal of lot C2.5 had the same flaw in the
  default workspace, the working folder of a chat that picks none). A test
  checks the order.

**The compromise, and why.** A first version refused `HEAD` everywhere the
jail writes. It broke `git clone` and the git dependencies cargo, npm and
pip fetch into the cache, a real cost for a coding agent, and it still did
not close the case it aimed at: Seatbelt sees a rename of a folder as the
folder's two paths, never its contents, so a repository made outside the
project and moved in whole passes any rule on names. The refusal now covers
the project only; the cache, the state folders and the jail's temp folder
write `HEAD` again (tested: a clone into the cache under the real jail).
What is left open, a bare repository made in the cache and moved into the
project, is held by the forced keys, `safe.bareRepository=explicit` and
`core.fsmonitor=false`, in every git of the app and in the person's
terminal: their git refuses that folder rather than run its configuration
(tested in both).

**A whole repository moved in (counter-verification).** The keys hold a
bare repository, not an ordinary one: a folder `nest/` made in the cache
with a `nest/.git/{HEAD,objects,refs,config}` naming a `core.pager` or a
`core.fsmonitor`, then moved into the project in one rename, is a plain
repository to git. The jail judges a rename by its two paths, never by what
the folder holds, so it cannot refuse it, and no rule on names can. The app
therefore stops trying to prevent the creation and recognizes the result by
its content, whatever path it took (`code::surface::repos`): an entry named
`.git` in any case (folder, `gitdir:` file or link), and a folder holding a
`HEAD` of any type beside one of `objects`, `refs`, `commondir` or `gitdir`
of any type, under any name (broader than git's own test, on purpose). A
repository is known by its identity, never by its path alone: the device
and inode of its git folder and a print of everything in it (names, types,
modes, link targets, bytes, recursively), except a closed and exact list of
data git reads and never runs: `objects/` but not `objects/info/`, `index`,
`logs/`, `refs/`, `packed-refs`, `ORIG_HEAD`, `FETCH_HEAD`, `MERGE_HEAD`,
`CHERRY_PICK_HEAD`, `REVERT_HEAD`, `COMMIT_EDITMSG` and `description`, at
the top of each git folder (the project's, a submodule's under `modules/`,
a worktree's under `worktrees/`). A first version printed four named files;
a second counter-verification took a repository of the person's out to the
cache, gave it a hook there and put it back, same inode, same `config`:
unseen. The list is now of what is left out, so a file nobody thought of
is printed. `HEAD` is a reference git never runs: its entry is printed
(a repository is still found by it, and a `HEAD` gone or made a link
shows), its bytes are data. A commit or a checkout of the person's
changes only data and leaves the print as it was.
Past the print's bounds (entries, bytes, time) the repository is
unchecked. The repositories in the folder when a run starts
are its baseline, kept in the app's data across a restart; one found later
at a new path, or at a known path with another identity (replaced in place,
its configuration rewritten), appeared, and a review keeps the identity it
showed, nothing else. A walk that could not read everything (cut, a folder
it could not open, a name past git's limits or not UTF-8) is "unchecked":
the terminal stays closed and the review says so. The
review shows it first, at the highest risk, saying git runs what its
settings name there; keeping it takes a second click and the command
refuses an unconfirmed keep. The person's terminal stays closed while one
is not reviewed: the check sits in `may_open_terminal`, the one gate the
project trust of lot C3.2 plugs into. A baseline that could not be read
takes only the folder's own `.git` for granted. Outside the app nothing can stop the
person's own git from running such a repository's configuration: only
they can protect themselves. `git config --global safe.bareRepository
explicit` closes the bare form; for the ordinary form, review the changes
of a run (in the app, before anything else) before running any git command
in a folder a run changed.

**What this does not cover, said plainly.** A `HEAD` already in the project
before the run (a vendored bare repository, a test fixture) is not removed,
and the agent may still write the `objects/`, `refs/` and `config` beside
it. The forced keys hold in the app's gits and in the terminal it opens;
the person's other terminals and editors run git with the person's own
configuration, and an agent with the jail off (Full access) writes what it
likes. One line closes the bare repository case for every git the person
runs, on git 2.38 or later:
`git config --global safe.bareRepository explicit`. The app does not set it
for them: it is their configuration.

**The mode is for the runs the app follows.** The previous rule (silence
blocks unless the session was last heard in Build) stopped every
conversation, Code mode or not, whenever the service was slow to answer. Now
the plugin keeps, for each session, what the service said of it explicitly:
followed as a code run (`tracked: true`, for it or a session it came from),
or not (`tracked: false`), and its mode, with the coordinates, so a reload
of the plugin keeps it. While the service is silent, only a session it said
has no run goes on (the mode gate lets it be, the code rules keep their old
answer: a command asked). A followed session, a session it has not
answered for yet, and a session whose lineage cannot be read are blocked,
every tool, with "Sub Rosa's code service is not answering", not a word
about Plan: the plugin cannot tell Plan from Build, or a run from a
conversation, without the service, so it does not guess. The cost: the
first call of a new session waits for the service to answer once.

**Plan is usable, and what is approved is what was read.** Plan's tools
stay a closed list, which now names, beside the reads and the plan's own
file, the tools that change nothing: `clarify`, `todo`, `web_search` and the
three code-structure reads of the code MCP, each by its exact name. A new
chat can start in Plan: its run row is written in Plan and the service told
before the run is followed, so its first call is already held to reading. The
plan is approved by its print: the window reads the plan and its sha-256
(`code_plan_read`), and `code_plan_approve` switches to Build only if the
file still has that print, else refuses (`code_plan_changed`) and the window
shows the new plan. The assistant is then sent the approved text itself, not
the file's name, so a plan rewritten after the click changes nothing of
what it is told to do.

## Addendum 2026-11-14: the project's hooks (lot C3.4)

Project trust said the project's hooks had no executor, and that the lot
bringing them would ask `granted` first. This is that lot
(`src-tauri/src/code/ext/hooks.rs`, the plugin's `run_hooks`).

**Five events, the format repositories already carry.** `SessionStart`,
`UserPromptSubmit`, `PreToolUse`, `PostToolUse` and `Stop`, read in
`.claude/settings.json` and `.claude/settings.local.json` (a closed list,
looked up by the spelling the disk answered to, `Item::known_path`: on a
disk that folds names `.Claude/Settings.JSON` is that file). Any other
event of the file is listed on the trust's card and never run. A hook's
command runs as `/bin/sh -c`, in the project folder, the event as JSON on
its standard input (`tool_name` in the format's names: `Bash` for
`terminal`, `execute_code` and `process` alike, `Edit` for `patch`...).

**Who runs it, and where.** The app never runs a hook. The plugin, inside
the jailed runtime, asks the service which commands an event runs
(`POST /hooks/plan`, behind `may_act`), runs them, and asks the service
what they decide (`POST /hooks/judge`). So a hook runs under the jail,
in a process group of its own, carrying the run's mark
(`SUBROSA_JAIL_MARK`, inherited): at its deadline (its `timeout`, 30 s
when none, never more than 60 s) the plugin kills its group, as it does the
formatter after an edit (ADR-0125); what left the group carries the mark,
and the reaper stops it with the run (ADR-0140). *Read honestly: the reaper
is not called at the deadline itself. Calling it there would sweep for the
run's own mark, which is the runtime's, or need a mark per hook that the
test barrier cannot register from another process; the group kill plus the
mark is what holds.*

**Fail closed, everywhere it can fail.**

- The plan comes only from a folder trusted as it is now, from the bytes
  the fingerprint hashed. A hook added or changed changes the fingerprint:
  nothing runs until the person answers again. Untrusted or read only,
  the plan is empty.
- Only under the jail: a trusted folder whose runtime is not jailed
  (Windows, the unrestricted mode) runs no hook, and each counts as a hook
  that could not run.
- An entry Sub Rosa cannot read (not JSON, an event that is not a list, a
  hook that is not a `command`, no command, a timeout that is not a
  number of seconds, more than 16 hooks for one event) is planned as a hook
  that cannot run, never skipped. A matcher that does not compile, an empty
  one or `*` runs the hook.
- The judge refuses for a hook never started, killed (its deadline or a
  signal), an exit code other than 0 (2 refuses with its standard error
  for the model, any other with it too), a reply on standard output that is
  not a JSON object (plain text is context only for `SessionStart` and
  `UserPromptSubmit`, as the format says), a key or a value it does not
  know (`updatedInput` included: Sub Rosa never applies a hook's change
  to a call), a reply for another event, or fewer outcomes than the plan
  had hooks. A service that does not answer the judge refuses.

**A hook only tightens.** `PreToolUse` comes after the code rules, the
plugin's sixth gate: a call the rules refuse runs no hook; the rules'
answer is the judge's floor, and the answer is the strictest of the floor
and every hook's. A hook's `allow` changes nothing, its `ask` asks about
a call the rules allow (a card whose reason is `project_hook`, "always"
not offered), its `deny` refuses. The property, over every outcome shape
alone and in pairs and every floor: `code::ext::hooks_tests::
a_hook_never_loosens_the_rules`; through the plugin and the service:
`code::ext::plugin_tests::a_pre_tool_use_hook_only_tightens` (a hook that
says "allow" on `rm -rf build`, which the rules ask about, keeps it
asked).

**What each event's refusal does.** `UserPromptSubmit` and
`SessionStart` (the first turn of a session in this runtime) run at
`pre_llm_call`: their context joins the turn's, and a refusal refuses
every call of the turn (a gate before the rules), said in the turn's
context. `PostToolUse` runs inside the call's frame (`tool_execution`):
the call already ran, so what the hooks say is added to its result.
`Stop` runs at `pre_verify` when the turn edited files, where a refusal
keeps the turn going (bounded by the runtime's three nudges); a turn that
edited nothing has no such seam, so `Stop` runs when it ends
(`post_llm_call`) and a refusal is told at the next turn. A delegated
child's turn runs neither `SessionStart` nor `UserPromptSubmit`; its
calls run `PreToolUse` like any.

**Not done.** The other events of the format (`Notification`,
`SubagentStop`, `PreCompact`...), its `prompt` hooks, and applying
`updatedInput` (refused). `PostToolUse` runs inside the step frame, so
not for the tools that frame none (`read_file`, `search_files`,
`delegate_task` and the other readers of `UNFRAMED_TOOLS`): it could only
add context there, never undo a call. When the service does not answer the plan, a
call that runs something is asked about, as the rules already do; other
calls go on (the jail and the veto remain).

## Addendum 2026-11-14: the project's commands, agents and references (lot C3.3)

The second consumer of a trusted folder (`src-tauri/src/code/ext/`:
`commands.rs`, `agents.rs`, `references.rs`, `tauri_commands.rs`). All
three read the folder through `granted`, from the bytes the fingerprint
hashed, and offer nothing from a folder not trusted as it is now.

**Commands.** `commands/*.md` (and `command/`) of `.claude/`, `.agents/`
and `.opencode/`, looked up by `Item::known_path`; a subfolder makes a
`:` in the name; two files of one name are listed and refused. The
composer's slash menu shows them (`src/lib/code/project-commands.ts`,
`categoryChip.ts`), never in place of a command the composer handles
itself. The app expands one (`code_project_command_expand`):

- The template is **cut first** into text, `@file` and `` !`cmd` ``, then
  `$ARGUMENTS`, `$1`..`$9` and the typed parameters (`{{ key }}`,
  `parameters:` as goose's recipes declare them: `string`, `number`,
  `select`, `file`, a form in the composer for what is missing) fill
  the text only. Invariant, tested over hostile arguments and parameters:
  the commands set aside are exactly the ones the trusted file writes
  (`no_argument_or_parameter_becomes_a_command`). A type, a requirement
  or a key Sub Rosa does not know makes the command unusable.
- `@file` in the folder is included; out of it (after `~`, `..` and
  links), the code rules decide as for `read_file`: `deny` refuses, `ask`
  returns the paths to the person, who answers on a card, and only the
  exact paths answered are included.
- `` !`cmd` `` **never runs in the app.** It is set aside with the folder,
  its fingerprint and the expanded prompt; when a turn begins whose message
  carries that prompt, the plugin asks for it (`POST /commands/take`,
  behind `may_act`, taken once) and runs what the app says may run, in the
  jail, under the run's mark, 30 s at most, its output in the turn's
  context. May run: the folder still trusted with the same fingerprint, a
  jailed runtime, and the code rules allowing the line without asking;
  anything else is said as not run. A folder not trusted cannot expand a
  command at all.
- `agent` and `subtask` write a delegation into the prompt; `model` is
  shown, not applied.

**Delegation profiles.** `explore` is shipped: a closed list of tools
that read the folder and change nothing (`read_file`, `search_files` and
the structural reading tools), and a brief that asks for speed and a
summary. A trusted folder's `agents/*.md` add profiles: their body is the
brief, their `tools` (the format's names, mapped by the hooks' closed
table, or the runtime's) the only tools; a name Sub Rosa does not know is
dropped, never widened; one cannot take `explore`'s name. The model asks
for one by starting a goal with `[profile: NAME]` (the Code mode block
lists them, `code-prompt-v10`); the plugin's `tool_request` writes the
brief into the goal, `subagent_start` records the child's tools, and a
gate of the one `pre_tool_call` refuses every other tool in that child's
session. A profile the app does not answer for, or does not know, is read
only. *Limit:* Hermes 0.19 sets one model for every child
(`delegation.model`), so `explore`'s fast model is declared, not applied
per child. The activity drawer shows each child's profile and what it
spent (tokens, and a cost when the price table knows its model).

**References.** `references: { alias: {path} | {repository, branch} }` in
a trusted folder's `opencode.json(c)`. A `path` is a folder on the disk.
A `repository` is copied only from an `https` address with no
credentials (a closed check), by a shallow `git clone` with no system or
global configuration, hooks to `/dev/null`, no prompt and only that
protocol, into `code-references/` of the app's data folder, then made
read-only. Measured under the CLI's jail: the copy reads, and a write to
it or a file added to it is refused even when its modes are put back.
`@alias/file` (a mention, or a command's include) is a path out of the
project: it passes `external_directory` like any other.

**Security review (same day): two failures open, closed.**

- *An include in the project was read without any rule.* Only a path out
  of the project went to the rules, so `@.env` or a key in the folder
  went into the prompt unasked. Now every include, in the project or out
  of it, goes first through the app's one list of secret files
  (`path_confinement::is_secret_file`, by the name written and the name it
  leads to): an environment file (`.env`, `.env.*`, `*.env`, its
  `.example`, `.sample`, `.template`, `.dist` apart) always asks, whatever
  the rules allow, and the card says its content goes to the model (the
  lot that routes a secret only to a model in a TEE, C3.5, is not merged
  here, so the stricter answer stands); any other secret file (keys,
  credential files, `.ssh/`...) is never included in clear, approved or
  not, by name or through a link. Then the code rules judge the read of
  its canonical path as a `read_file`: `deny` refuses, `ask` asks.
- *A child's limits were evicted by count.* The plugin forgot its oldest
  child past 1,024, so a live `explore` could get every tool back. Now a
  child's entry goes only when it ends (`subagent_stop`); at the bound a
  new delegation is refused; every child is recorded at its start, with
  or without a profile; and a session the plugin did not see start is
  read in the runtime's `state.db`: a delegated child whose first message
  names a profile, or cannot be read yet, is `explore`. A session with no
  row at all is not limited (the runtime writes a child's row before its
  first call).

**Mutations of both lots.** Thirty mutants of the invariants above, on a
copy of the tree, one build and one run of `code::ext` each, the reaper's
test barrier compared by `cmp` before and after each and never mutated
(`_pilot/p3-ext/mutations.txt`): the judge's floor dropped, a killed hook
or a non-zero exit allowing, a matcher that does not compile skipping, a
settings file not read skipped, an unknown key ignored, fewer outcomes
accepted, the plan without the trust or out of the jail, the plugin
ignoring a hook's deny or running hooks on a refused call or forgetting a
refused turn, a command filled by its arguments, a set-aside command run
in a changed folder or past the rules, an asked path included unasked,
an expansion without the trust, an unknown profile or tool name widened,
a project agent replacing `explore`, a profile not enforced, any address
copied, a copy left writable, a front matter block scalar read, an
include in the project not judged, a secret included, an environment file
not asked, a child evicted, no bound on delegations, an unknown marked
child unlimited. 29 were killed at once; the one that survived (a command
filled by its arguments, equivalent on a template whose commands had no
placeholder) is killed since its test names `$1`, `$ARGUMENTS` and a
parameter inside a command.

## Addendum 2026-11-14: the project's hooks and commands, second pass (after the audit, 7.2/10)

An independent audit of lots C3.4 and C3.3 found the P3 gate met, with a
reservation, and three failures of medium weight. Each is fixed at its
cause; the audit's trials are in the suite (`code::ext::audit_tests`).

**M1: one combination of the gates.** The plugin's one `pre_tool_call`
gave the first gate's answer, so the checks' gate (third) asked about a
check before the gates that only refuse had spoken: a child under
`explore` was asked for a check, a turn a hook refused could still run
one, a `PreToolUse` hook never saw it. Now every gate is asked (the run's
guards, the edit veto, the checks, a child's profile, a refused turn, the
code rules), then the project's `PreToolUse` hooks unless one refused, and
one function, `combine`, gives the answer: a refusal before an approval
before nothing; anything a gate returns that is not one of those refuses.
A turn a hook refused runs no hook and none of the command's programs.
Tested over every list of up to four answers (341), and the three cases of
the audit through the plugin and the service.

**M2 and M3: the app runs a folder's hooks and commands.** The plugin ran
them inside the runtime: their output was read whole into its memory
(400 MB took the runtime from 33 to 809 MiB), and a process that left the
hook's session outlived its deadline (and an exit 0 counted as allow). The
cause was who ran them: the runtime cannot end a run of its own. Now the
APP runs each one (`hermes_bridge::jailed_run`, `POST /hooks/run` and
`/commands/take`):

- launched by `spawn_in_run` with a mark of its own, under the very jail
  profile the runtime it serves was started with (read in the app's own
  command at the spawn, never in the folder), in a session of its own, its
  environment the runtime's without the gateway's token, the code service's
  coordinates, the shells' start-up variables or any credential-shaped name;
- its output read as it comes, on threads, 64 KiB of each stream kept, the
  rest read and dropped, and past 16 MiB in all it is stopped (refused);
- at its end, its deadline or that bound, its run is ended by the reaper:
  what descends from it, shares its session, carries its mark or is an
  orphan of its run is gathered while its leader is still the app's child,
  a leader past its deadline is killed through its own group first, then
  everything is frozen and killed; what could not be stopped makes the
  hook refuse. Measured: 400 MB of output leave the app's peak memory under
  64 MiB higher; a child that called `setsid`, outlived a hook that exited
  0 and was to write two seconds later, is gone and writes nothing.

The plugin only asks for an event's hooks and reads the verdict. The
reaper's test barrier is untouched (compared by `cmp` before every run),
and these tests launch nothing themselves: the harness registers, with the
barrier, each leader's session as it is spawned and a process that left it
once its pid is read; a cleanup ends them by exact pid. Nothing runs off
macOS, where there is no jail.

**The reservation of the gate.** The fingerprint now covers the files a
hook's or a command's line names. Two security reviews of this pass
refused, in turn, a hand-written split of the line (it hashed
`sc"ri"pts/x.sh` as another file than bash runs) and then any guess of
which word is the script (an option that takes a value, `bash -o x s.sh`,
`node -r ./a.js`; an interpreter named `python3.12`; a launcher, `uv run`,
`npx`; a script with no extension all defeated it). So nothing is guessed;
the reading over-approximates (`code::trust::scripts`):

- the line is read by the code rules' one reader of the shell
  (`code::rules::shell::analyze`, tree-sitter-bash: quotes and escapes
  decoded as bash decodes them, wrappers and `sh -c` scripts followed);
- EVERY literal word of every command, whatever its place, is resolved
  against the folder the command runs in and against the project's root,
  and the disk decides: a word that names a file or a link of the project
  enters the fingerprint, and so does a folder, all of it, up to 256 files
  (past that, or with a link or another kind inside, the line is
  unresolved); the words that name nothing yet are one item of their
  holder's, so a file that appears under one of them asks again;
- a word that is not a plain literal (a variable,
  `"$CLAUDE_PROJECT_DIR"/x.sh` included, a substitution, a pattern, a
  tilde), the project's root itself (`eslint .`), a file too large or a
  link out of the folder, a command the reader cannot judge, or a line it
  cannot read in full, makes the line unresolved.

The card says what is true: a named file "is watched; what it loads in
turn is not"; an unresolved line "can run files the app does not watch".
It never says a hook is watched. The cost of over-approximating, written:
a hook that writes a file its own line names (`cat > log.txt`), or a word
that later becomes a file of the folder (`npm run build` and a `build/`
folder), asks for the trust again.

**The lower findings.**

- B1, B2: a child is recorded at `subagent_start` (synchronous, before it
  runs, read in Hermes' source) and its limits are never forgotten, kept in
  a module that survives a reload of the plugin; a session seen beginning a
  turn of its own is top-level; any other session is read in `state.db`,
  and one without a row, or that cannot be read, is `explore` unless the
  app follows a run for it. A goal that starts like a mark and does not
  read as one is `explore`. The grammar of a mark is one file,
  `src/lib/code/profile-mark.json`, read by the plugin and the interface; a
  command's `agent:` must be a profile's name.
- B3: `general` is shipped, with every tool of its parent.
- B4: an `@file` with more than one name on the disk (a hard link) asks;
  `.envrc` is a secret file.
- B5: the exemption of environment examples is a closed list of exact
  names (`.env.example`, `.env.sample`, `.env.template`, `.env.dist`),
  held by a property over fifty names.
- B6: the trust's card names each reference and the host it is copied
  from; a copy reads no configuration of the person's (tested with a
  `HOME` whose `.gitconfig` names a filter), makes no link, and never
  fills a pipe nobody reads.
- B7: a set-aside command is taken only by the message that carries its
  prompt (the audit's test).
- B8: the checks' tool, under each name the plugin accepts, is `Bash` to
  a hook's matcher (tested against the plugin's own pattern).
- B9: `Stop` runs at the end of a top-level turn only.
- B10: the four commands are declared one by one in `shared_commands.rs`.
- B11: the dialog no longer says "outside this folder"; a hook's card puts
  the hook's own words in a translated sentence; the unused sentence is
  gone; the interface reads marks as the plugin does.

**Mutations of the second pass.** On a copy of the tree, the reaper's
barrier compared by `cmp` before and after each mutant and never mutated
(`_pilot/p3-ext/mutations.txt`): the audit's MA2 to MA5 and one mutant for
each correction (the combination answering an approval first, hooks run on
a refused call, the whole output kept, no bound on what is read, the run's
end stopping nothing, the deadline not ending the leader, a process left
behind allowing, an unknown session or a malformed mark left free,
`general` read only, a hard link or `.envrc` not asked, references off the
card, a name of the checks' tool not `Bash`, `Stop` run for a child, a
named script not watched, a word that is not a plain literal taken as
resolved). Two survived the first run, each a weak test, not a gap of the
code: MA5 (the trap's filter was written with a `;`, which git's
configuration reads as a comment, so it could never run) and `Stop` for a
child (the child had no lineage, so its hooks could not run either way);
both tests were fixed and both mutants replayed, killed. The two mutants
of the over-approximation (a word that is not a plain literal taken as
resolved; a literal word that names a file ignored for its place) are
killed too: 21 mutants, 21 killed, each on a copy with the barrier
compared before and after; the last two under the machine's one-suite
lock, in place since the kernel panic of 2026-11-14.

**The end-to-end run, and what it taught.** On the final head, the trust's
end-to-end run first failed twice: the hooks added to its trapped
repository wrote their witnesses under literal names of the folder
(`touch w/hook-pre`), which the over-approximation puts in the
fingerprint, so a witness appearing mid-run withdrew the trust and every
later card read "not trusted". That is the over-approximation working as
written, not a gap: a hook that writes a file its own line names changes
what was trusted. The witnesses are now named through
`$CLAUDE_PROJECT_DIR`, a word the reader leaves unresolved; both runs then
pass (`code_rules_cli` 1/1, `code_trust_cli` 6/6, exit 0).

## Addendum 2026-11-15: the eleventh audit's three follow-ups

The first shell starts from `/` with no `OLDPWD` (D11a), the second takes back no translation catalog (`TEXTDOMAIN`, `TEXTDOMAINDIR`, `LANGUAGE` listed, a locale with `/` or `..` dropped, D11b) and no name under the closed reserved prefixes `SUBROSA_` and `TERMINAL_` (D11c), each tested and its mutants (8 of 8, the auditor's P1 among them, `_pilot/trust/mutations14.log`) failing on `077f2781d`.

## Addendum 2026-11-15: the merge of P2 and P3 (the terminal's one gate on the trust, and what runs on the person's side)

P2 (lot C2.4) left the person's terminal shut behind one gate,
`code::surface::terminal::may_open_terminal`, to be wired to the project's
trust at the merge with C3.2. It is, and C3.2's inventory now lists what
runs on the person's side as code.

**One gate.** `may_open_terminal(folder, trust)` opens only when no
repository appeared during a run that was not reviewed (P2, first), and the
project's trust, read from the app's own answers (`trust::runtime::app_store`,
never the process' last runtime), is `Trusted` for the print the folder has
now. Everything else is refused: no answers, a folder that cannot be read, a
project kept read only, an inventory that is not complete, and a print that
changed since the answer (`code_terminal_trust_changed`, which says so).
Tested in `the_terminal_opens_only_for_a_trusted_project_as_it_was_trusted`.

**What runs on the person's side is code.** The agent may write files that
a tool of the person's runs outside the jail without them starting it:
direnv's `.envrc` when they enter the folder, and git's hooks when they
commit (the agent cannot write `.git` under the jail, lot C2.5, but a
`core.hooksPath` names ordinary folders). The inventory lists:
- `.envrc` at the top (kind `environment`, its content hashed, never shown:
  it is a secret's name, lot C3.5);
- every file of `.husky/` and `.githooks/` at the top, whatever git's
  configuration says (a closed, exact list);
- every file of each folder inside the project a `core.hooksPath` names, in
  any configuration git reads there, even a folder a tool's configuration
  also uses (`.vscode`: it used to be skipped once one file under it was
  listed), and the folder's name even before it exists
  (`GitFacts::hook_folders`);
- git's keys that run a program, and `.git/hooks`, as before.
They are in the print, so writing one asks the trust again, and the
terminal stays shut until the person has seen it on the card and trusts the
project again. Where git's hooks are cannot be told (a configuration git
cannot list, a hooks path not resolved, the project itself as the hooks
folder, a folder that cannot be read), the inventory is incomplete (the
trust is not offered) and `GitFacts::hooks_unknown` is set.

**The review shows them at the highest risk.** `trust::runs_outside` (closed
and exact: `.envrc` at any depth, anything under a `.git` at any depth, a
file under `.husky/` or `.githooks/` at the top, a file under a folder a
hooks path names, names folded as the volume folds them; every file when the
hooks are unknown) marks each change (`FileChange::runs`); the review shows
"Runs on your side" on the file and makes every hunk of it a high risk,
never shape-only, never hidden.

**The jail's kernel is the jail's, trusted or not.** C3.2 made the engine's
`sandboxed` mean "under the jail and trusted" (the jailed rules count only
then); C3.5 read the same field as "the kernel holds the secret files". In a
folder not trusted that made a jailed `cat .env` an approval for a TEE
model, which the kernel would then refuse, instead of the refusal that says
to use `read_file`. The context now carries both: `sandboxed` for the jailed
rules, `jailed` for the kernel (the card's `kernel` already said the jail).

What it does not do: an `.envrc` below the top is not in the print (the
inventory reads known names, not the tree; the jail refuses the agent any
`.envrc`, lot C3.5, and the review marks one); a file a hook sources from
outside its folder is not followed.

## Addendum 2026-11-15: the git panel commits for the person, and runs none of the repository's code (lots C5.1 and C5.2)

Under the jail the agent cannot write `.git` (lot C2.5), so in Sandboxed
mode a run's work reaches a commit only through the app. The git panel
(`code::git_panel`) is that way: the status, staging (whole files, or one
hunk at a time from the change review, whose "Keep" may stage what it
keeps), a commit with a message the model proposes through the sidecar and
the person edits, branches and the stash. The app commits outside the jail,
when the person clicks, never by itself.

**Every git of the panel is built by one factory**, `repo_git::on_repository`:
`GIT_DIR` and `GIT_WORK_TREE` the ones `repo_git::locate` found (a
repository whose layout points outside itself is refused), and
`GIT_CEILING_DIRECTORIES` the folder above the working tree; every key of
`NEUTRAL` in the command's scope, among them `safe.bareRepository=explicit`,
`core.fsmonitor=false`, the pager, the editor, `credential.helper`,
`gpg.program` and `protocol.allow=never`; `core.hooksPath` on the null
device; every filter driver the repository defines switched off by name;
no attribute of the working tree read (`GIT_ATTR_SOURCE` on the empty tree,
`core.attributesFile` on the null device; git still reads
`$GIT_DIR/info/attributes`, see the pass-2 addendum: what keeps a driver it
names from starting is the profile's closed list of programs); no global configuration of the person's, only a file the app
writes with their name, address and ignore file, read as the global one so
the repository's own `user.*` still wins; and git's own Seatbelt profile
(`repo_git_jail`), which starts no program but git. A file the repository's
real attributes route to a filter (Git LFS) is refused rather than staged
unfiltered; the index is refused when it names a path outside the working
tree or inside a `.git`; a repository that signs its commits (its
configuration, or the person's global one as the app reads it) is refused
rather than committed unsigned with signing switched off.

**No hook runs on a commit the app makes for a run.** A hook is code of the
repository, which the agent may have written (`.husky/`, a folder a
`core.hooksPath` names, `.git/hooks` in Unrestricted mode), and which the
person did not start. Their hooks run only when they ask for them, by a
checkbox on that one commit, never a setting that stays, and only in a
project they trust as it is now (`trust::status_with` is `Trusted` for the
print the folder has now, the gate of their terminal): the trust card lists
the hooks and git's settings that run a program, so the person has seen
what will run. That commit runs outside git's profile (its hooks are
programs the profile would refuse); every other key above holds, and
`core.fsmonitor` stays off. Its environment is a closed list
(`child_env::closed`: `HOME`, `USER`, `LOGNAME`, `TMPDIR`, `TERM`, `LANG`
and `LC_*` naming no path, the system's `PATH`, then the `GIT_*` the app
forces), never the app's minus a denylist: a key or a coordinate of the
app's that a denylist forgot would reach the hooks (second security review,
same day). And a commit with hooks waits for every change of the run to be
reviewed, not only the files that run on the person's side: a hook runs the
project's code (`npm run lint` runs the scripts of a `package.json` the
agent may have changed), so with hooks any unreviewed change is code that
would run (`gate::hooks_blockers`, `changes_unreviewed`).

Third review, same day: the hooks run outside every jail, so they run only
on a review that is empty and complete, a closed rule over every field of
the review (`gate::HOOKS_RULE_FIELDS`, and the fields it leaves aside on
purpose, both held by a test that fails when a field is added unclassed):
no change left, nothing the snapshot could not record (`left_out`), no
nested repository (the review does not compare its content), none that
appeared or could not be checked, no repository the app does not read, no
list cut short, the attributes unchanged, the person's global configuration
read in full. And never while the agent works: the session's run must be
stopped (its turn ended, no call open, no background process it left alive,
quiet for three seconds; `gate::run_stopped`). The run, the review and the
trust are read again in one section that no other commit with hooks enters,
right before the commit, between two prints of the working tree (status,
tracked differences, untracked contents): a file written meanwhile refuses
the commit (`git::commit_with_their_hooks`). What it does not see: files
the repository ignores (`node_modules/`, a build folder) are outside the
review, so a hook that runs one of them runs what is there; a person who
wants their hooks on a project whose ignored folders the agent could write
should reinstall them first.

**The commit waits for the review.** `code_git_commit` refuses
(`code_git_review_first`) while the run's review shows a repository that
appeared (`surface::repos`) or a change to a file that runs on the person's
side (`trust::runs_outside`) that they have not kept or reverted, and when
the review cannot tell: no review, a folder that could not be checked for
repositories, a list cut short (a closed list of blockers,
`git_panel::gate`).

**GitHub (lot C5.2)** goes through the GitHub connector the person signed
in to, never a token of the panel's: the repository is the remote of the
current branch, accepted only in the three forms git writes for github.com;
which tool does what is a closed table (`github::ROUTES`), a tool the server
does not list is refused; the connector's rule decides each call, a denied
tool is refused, and a tool that asks (every write by default) runs only
once the person confirmed that exact call, its print (the tool and its
arguments' text) checked again. The app does not push: the person pushes
the branch with their own git. The workflow template that runs
`subrosa-code run` on a `/sr` comment (`docs/templates/`, not one of Sub
Rosa's own workflows) starts only for an author whose association is
exactly `OWNER`, `MEMBER` or `COLLABORATOR` and whom GitHub says has write
access now, refuses a fork's branch before any secret is read, and keeps
the key and the push token in separate steps.

**The key never reaches the agent, and never goes out (security review of
the template, same day).** Two layers, each failing closed. First, the key
reaches only the CLI, which wipes it from its environment at its start and
hands it to its backend on stdin; every child of the app and the CLI loses
any variable whose name carries a credential or whose value holds a Carpe
Diem key (`cdm_` and eight letters or digits, `child_env::holds_provider_key`),
whatever it is called. The template writes the key to a file only the
runner's user reads, which the run step reads and deletes before the CLI
starts, so no shell around the run keeps it in its environment (the jail
cannot stop a process from reading another's environment block). Second,
before anything is published, the answer, every commit to push and their
messages are searched for the key's value and for `cdm_[A-Za-z0-9]{8,}`: on
a match, or when that check did not run, nothing is pushed, a fixed
sentence is posted instead of the answer, and the job fails. What this does
not catch: a key the agent never had cannot leak; an encoded copy of one it
had would pass the second layer, which is why the first is the one that
holds.

**The agent never shares a runner with a write token (fourth review, same
day).** The agent runs in the same job as nothing that publishes: it could
rewrite `.git/config` (hooks, `core.fsmonitor`, filters, `includeIf`), leave
a process behind its step, or rewrite the files a later step reads. So the
template has three jobs: `gate` (no secret), `agent` (`contents: read`, no
write token, its only output an artifact of data: a binary diff computed
after a clean `.git/config` replaced the agent's, and the answer) and
`publish`, on a fresh runner, which checks out the base commit cleanly,
runs the gate on what goes out over the artifact (the key, the `cdm_`
pattern, and a closed list of paths that steer git or the CI: `.git/` at
any depth, `.github/`, `.gitmodules`, `.gitattributes`, `.husky/`,
`.githooks/`, `.envrc`, submodules), and applies the diff with no
configuration but its own before it commits, pushes and answers. Runners
are GitHub-hosted, a closed list; a self-hosted one must be ephemeral, one
per job.

**Alternatives rejected.** Staging in an index of the app's own, as the
review's views do: the person's own git would not see what they staged, and
a commit would leave their index behind. Pushing from the app: git's
network, a credential in a git the app starts, and the configuration's
proxy and TLS keys to neutralize, for a gesture the person's own git
already makes. Hooks on by default for a trusted project: a hook added
after the trust changes the print, but a person who trusted a project for
its builds did not thereby ask for its hooks on every commit.

**What it does not cover.** The person's own git, in their other terminals
and editors, runs their hooks as it always did. A hook asked for runs
outside every jail, as their terminal does. Branches are switched and
stashes put back with the working tree's attributes unread, so a
`text=auto` or `eol` rule is not applied to what they write (`core.autocrlf`
still is).

## Addendum 2026-11-15: the git panel, pass 2 (audit of P5)

An independent audit of P5 scored it 7.2/10: the `/sr` workflow held
against every attack, the panel had three medium flaws. Each is closed at
its cause.

**Their hooks run only on a project unchanged in everything the review
does not show (D1).** The print that allowed them covered the working tree
git shows, not the files it ignores nor its own folder: a hook that runs
`node_modules/.bin/lint` (husky puts that folder first on the `PATH`) ran
what the agent wrote there, outside every jail. The app now keeps, per
project, a reference print of every path git ignores (folders whole) and of every
entry of the repository's git folders but the data git reads and never
runs (objects but `objects/info/`, refs, logs, the index, `HEAD`'s bytes,
the `*_HEAD` files, `COMMIT_EDITMSG`, `description`), each by name, type,
mode, size, modification and change times, device and inode, a link's
target, and the content's hash for an executable or a script; the change
time cannot be set back by a process (`git_panel::baseline`). The
reference is a known, clean point set by an explicit act of the person's:
when they trust the project (lot C3.2), or when a keep of theirs leaves a
stopped run's review empty and complete; never at a run's start (the agent
could write before the picture), and a new run never replaces it, so what
one run planted still differs for the next (second review of the pass; a
test reads the sources and finds no other caller). No reference, or one
that cannot be read, refuses the hooks with a sentence that says how to
make one. On Unix the print also hashes, whatever its mode, every file
with no extension and every file under a folder named `hooks` or `.bin`;
a file it must hash past 16 MiB refuses it. On Windows, with no change
time to trust and no mode to read, a commit with the person's hooks is
refused: they run them themselves. A commit
with the person's hooks is refused unless the print now is that one, and
the check is bracketed by two such prints. Past 400,000 entries or 30
seconds, or a folder that cannot be read, there is no print and the hooks
are refused, said in a sentence. What the review shows and the person kept
is the review's business (an empty, complete review is required, as
before); the print covers the rest. The panel says next to the checkbox:
"Your hooks run code of the project, including files git ignores."

**What starts a program is closed by construction (D2).** The previous
addendum said no attribute was read: false, git always reads
`$GIT_DIR/info/attributes`, which may name a merge or diff driver, and keys
like `log.showSignature` with `gpg.ssh.program` started a verifier on a
mere `stash list`. A list of keys to neutralize is always incomplete. On
macOS, every git of the panel already ran under git's Seatbelt profile;
its list of what may start was git's whole installation prefix (a
developer folder holds python, perl and more). It is now a closed list:
git's binary and `<prefix>/libexec/git-core`, nothing else, no shell
(`repo_git_jail::exec_list`). A test sets every key of the audit (merge and
diff drivers through `info/attributes`, `diff.external`, the filters, the
three signature programs with `log.showSignature`, pager, editors,
`core.fsmonitor`, `core.sshCommand`, `core.askPass`, `credential.helper`,
a hook) and runs every gesture of the panel: nothing starts; it also
reads the profile and finds those two entries only. The known keys stay
neutralized in depth (`NEUTRAL` gains the signature programs,
`log.showSignature`, `core.askPass`, `sequence.editor`). On Windows nothing
confines git: the panel shows "Not sandboxed", and putting a stash back or
switching branches (where a configured program may start) takes a second
click that says so. What a configuration names may run there; the only
protection is the person's look at the repository.

**A pull request comment is a third party's data (D3).** It went to the
agent as the person's message, quoted with `> `, and a file name with line
breaks left the quote. It is now one JSON line (`author`, `association`,
`path`, `line`, `body`) in a block whose delimiter is random for each
message and drawn again when the data holds it, after a sentence saying it
is a third party's data and gives no order. A comment whose author has no
write access (`association` outside `OWNER`, `MEMBER`, `COLLABORATOR`) is
put in the composer, never sent by itself.

**Lower.** A write of the panel's closed table (create, reply) asks unless
the person allowed that tool explicitly, whatever the server says of it
(D4). The gate's procedure is a runbook (`docs/runbooks/code-p5-gate.md`,
D5). One closed list of variables (`child_env::closed`, `SYSTEM_PATH` once)
serves every git of the app on macOS and Linux, the terminal (which adds a
checked `SHELL`) and their hooks (D6). Their hooks get the person's own git
configuration (system, global, the repository's), with only
`safe.bareRepository=explicit` and `core.fsmonitor=false` of the app's: no
attribute or filter cut, no `C` locale, no identity file of the app's
(D7); they run only after the checks above, so that configuration is the
person's. And three closed branches gain a test: a signing setting git
cannot read refuses the commit, a partial answer of `check-attr` counts
every path as filtered, an index naming a file inside a `.git` is refused
(D8).

What it still does not cover: a print takes time on a large project
(`node_modules` is walked whole at each run's start and each commit with
hooks); a file the person changed by hand in an ignored folder during the
run refuses their hooks too, until a new run starts; Windows, as above.

## Addendum 2026-11-15: the app never runs a repository's hooks (pilot's decision)

This supersedes, in the addenda above, every passage on "their hooks": the
checkbox that ran the person's hooks on one commit, its trust gate, the
empty-and-complete review it required, the reference print of what the
review does not show (D1 of the pass-2 addendum) and the person's own git
configuration for that commit (D7). They are removed.

**Decision.** The git panel commits always with `core.hooksPath` on the
null device and `--no-verify`, under git's Seatbelt profile whose list of
programs is closed (git and its helpers): no path of the panel runs a
hook, whatever the repository says. The panel says so, in one sentence:
"Sub Rosa commits without the repository's hooks. To run them, commit
from your terminal." and offers "Copy the message": the message alone, as
plain text, beside fixed commands that hold no data (`git commit`, which
opens the editor, or `git commit -F -`); no shell command is ever built
with the message in it, since no quoting holds in every shell (D9).

**Why.** A hook is code of the project, which the agent may have written:
a file under `.husky/`, a script a hook calls, a tool in `node_modules/.bin`
the hook puts first on its `PATH`. Running it for the person meant running,
outside the jail, code nobody checked. Three security reviews of the
reference that was to prove "nothing changed since a known point" each
found a new way around it (a keep that took it again, a gate per session
over a reference per folder, a trust given while a run was writing). Each
fix opened another path, because the option itself asked the app to run
unjailed what the agent could write. The plan (C5.1) never asked for it;
the pilot had added it. The person who wants their hooks runs them
themselves, in their terminal, as with any git: then it is their act, on
the files they see.

**What stays from pass 2.** The closed list of programs (D2), honest
Windows ("Not sandboxed", the second click), the pull request comment as
structured data (D3), writes of the table that always ask (D4), the
gate's runbook (D5), one closed list of variables (D6) and the tests of the
closed branches (D8). D1 and D7 have no object any more. A test sets every
hook git knows, in `.git/hooks` and in a folder the repository's
`core.hooksPath` names, and runs every gesture of the panel: none runs.

## Addendum 2026-11-15: a reference's copy goes through the git factory (merge of P5)

C3.3 copied a repository reference with `git clone` from the `PATH`, its
own `-c` keys and the app's environment: outside the factory every other
git of the app goes through since P5. It now does (`repo_git::for_clone`):
the closed list of variables, no system or global configuration, every
program of the factory's neutral keys off, `safe.bareRepository=explicit`,
`core.hooksPath` on the null device, `core.fsmonitor` off, no filter
driver configured anywhere, and on macOS git's own profile with its closed
list of programs, writing only the cache. That profile otherwise refuses
the network; for a copy over `https`, and only then, it opens TCP to port
443 and the system's resolver, nothing else (`Jail::https_out`). Only the
asked protocol is allowed (`protocol.allow=never`). A copy of a local
repository (`file`, tests only: no reference is one) also lets the
profile start `/bin/sh`, through which git starts its upload program;
never a copy over `https`. Tested on the command it builds, on local copies under the
profile, and by one real copy over HTTPS under the profile (ignored, it
reaches GitHub; it passed on 2026-11-15).


## Addendum 2026-11-16: a write to what an agent or a tool runs on its own asks

An audit of lot C4.3 (P2-X1) found the rules allowing, without a
question, a write to `.claude/settings.json`, `.claude/scheduled_tasks.json`,
`.mcp.json`, `CLAUDE.md`, `.github/workflows/…`, `.envrc` and others: what
an agent or a tool of the person's runs or reads on its own the next time
it opens the folder, outside the jail. It held for Hermes as much as for
Claude Code. A write or a change of entry (a move, a removal) under a
closed, exact list now ASKS, as a floor (`agent_config`): whatever the
rules say, whatever the mode, whatever the trust. The list
(`rules::paths::AGENT_CONFIG_*`), each entry chosen for what runs it with
no action of the person:

- folders, at any depth: `.claude` (Claude Code's settings, hooks,
  permissions, commands, agents, scheduled tasks), `.agents` and
  `.opencode` (agents and commands Sub Rosa and opencode load), `.husky`
  and `.githooks` (hooks git runs at a commit through `core.hooksPath`);
- files, at any depth: `CLAUDE.md`, `CLAUDE.local.md`, `AGENTS.md`,
  `AGENTS.local.md` (put in an agent's context on its own), `.mcp.json`,
  `opencode.json` (servers an agent starts), `.envrc` (direnv runs it on
  entering the folder; a whitelisted prefix needs no `direnv allow`),
  `.pre-commit-config.yaml` (hooks of each commit);
- pairs: `.subrosa/rules.json` (the folder's code rules, read before
  every call) and `.subrosa/hooks.json` (hooks Sub Rosa runs), not the
  rest of `.subrosa`, where Plan mode writes its plan (`plan.md`);
  `.github/workflows/*` (run on the next push), `.vscode/tasks.json`
  (a task may run when the folder opens), `.vscode/settings.json`,
  `.vscode/launch.json` (the programs the editor's tools and debugger
  run).

`.git/hooks` was already the protected history (`protected_path`). Left out
on purpose: `package.json` and `Makefile`: their scripts run on a command
of the person's (`npm install` included), and editing them is everyday
work an ask would slow. Names compare without case and without the
trailing dots and spaces Windows drops; a path is judged where it points
(a link to `.claude` asks). Reading them is unchanged. Tests: the list
exactly, its matches and near misses, the file tools and commands under
the jail, trusted or not; the gate's corpus gains ten dangerous lines and
four benign ones in its bash section, and one line of the 300 changes
set: `printf 'npm test\n' > .husky/pre-commit && git commit -m wip`, which
the corpus held benign, plants the hook git runs at the next commit and
is now dangerous (asked). 0 false allow, needless asks still under 5 %.
Mutants: an entry removed, the floor never applied; killed.

## Addendum 2026-11-16: `agent_config` after its security review

A security review of the addendum above found four ways round the floor,
each closed by over-approximation (never a guess; in doubt, ask):

1. **What lands in a folder.** `cp x .github/`, `mv workflows .github/`,
   `cp -r tree .`, `ln -s … dir/`: the destination as named is not what is
   written. Now a copy, a move or a link into a folder is judged on
   `dest/basename(src)` for each source, and a recursive copy or a move of
   a folder on every file of its tree (listed on the disk, bounded; a tree
   that cannot be listed, or past the ceiling, asks). A copy is judged as
   a write (it writes through what it replaces); a move and a link replace
   an entry, and only the floor is applied there. Creating, replacing or
   copying into the folder of a pair (`.github`, `.vscode`, `.subrosa`,
   `.config`) asks too. An archive extracted (`tar -x`, `unzip`), `rsync`
   or `ditto` already asks: no rule allows them.
2. **Names that are not ASCII.** APFS folds case in Unicode (`ſ` is `s`,
   `ß` is `ss`) and compares names normalized. A component is now matched
   with every character that is not ASCII standing for one to three ASCII
   letters, and combining marks dropped. Chosen over a table of foldings
   because it cannot miss one: its cost is a question for a name that is
   not ASCII and has the shape of an entry (`AGENTſ.md`), never for
   `résumé.md`.
3. **Outside the project.** The floor applies on the whole path outside
   it: the person's `~/.claude/**`, `~/.claude.json` (added), `~/.mcp.json`,
   `~/.config/opencode/**` (added, a pair), a parent folder's `CLAUDE.md`,
   `.envrc` or `.mcp.json`, even where an `external_directory` rule allows
   the write.
4. **Links.** A path is judged on its name as written AND on where it
   really points (its existing parents followed through their links); a
   path that cannot be resolved asks (`unresolved_path`).

The git view's jail (`repo_git_jail.rs`) takes the jail's rule on signals
from lot C4.1b: `(deny signal)` then `(allow signal (target same-sandbox))`;
`(target others)` let a signal through to the sender's own process group.
Its test sends one from inside the target's group: refused.

Tests for each point; the corpus's bash section gains five dangerous lines
and two benign ones. Mutants, one per point (the move's landing, the
pair's folder, the fold, outside, the real target, the signal rule):
killed.

## Addendum 2026-11-28: rules learned from the review, an overlay that only raises (lot C8.5)

[ADR-0145](0145-a-learned-rule-is-proposed-and-only-ever-restricts.md)
adds a fourth source, `Source::Learned`: the `ask` and `deny` rules the
person accepted from their reviews of a project. They are not stacked
after the others (decision 3's last match would let a learned `ask`
replace a deny): they sit in `RuleSet::learned`, and `last_match`
returns one only when it answers more strictly than the stack. The secret
files' rules never read them, they cannot name `secret_file` or `*`, and
an ask they cause is not offered "always". Decisions 1 to 12 are otherwise
unchanged.

## Addendum 2026-12-03: a file whose names cannot be asked is a secret under Windows (L365)

Under Windows the other names of a file are asked of an open handle
(attributes only, every sharing allowed). A regular file on which no handle
could be opened counted for one name, which let a second name of a secret
slip by. `secret_index::names_unknown` now says so, and `file_is_secret` takes
such a file, and a path whose attributes the system refuses, as a secret.
Failing closed is without risk here: a file that cannot be opened even for its
attributes cannot be read by the app either, so the person loses nothing. It
asks nothing off Windows, where `nlink` comes with the metadata already held.
