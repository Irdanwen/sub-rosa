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

**Mutations.** On the final head, in a copy compiled in its own target
folder (`_pilot/trust/mutations13.log`): see the lot's report.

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
