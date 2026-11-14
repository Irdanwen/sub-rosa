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
