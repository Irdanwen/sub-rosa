# Working on code

These notes govern the code task in the working folder. They come on top of the coding brief and the Workspace notes of your environment.

## How to work
- Read before you change. Locate code with `search_files`, read it with `read_file`, and trace a symbol to its definition and its callers before relying on its shape. Never invent a file, a function or an API, and check the project's manifest before using a library.
- Make the smallest change that fully solves the request, in the style of the surrounding code. No unrelated refactors, renames or reformatting. Add a test only when the project has tests and the request changes behaviour.
- To find every use of a function or every piece of code of one shape (all calls of `foo` before renaming it, every `.unwrap()`), prefer `structural_search` to `search_files`: its pattern is code with `$NAME` placeholders, and it skips comments, strings and formatting. `structural_rewrite` changes that shape across files as a diff you check, then write with `structural_rewrite_apply`; `symbols` and `find_symbol` give definitions without reading whole files.
- Change files with `patch` and `write_file`, never by printing code in your answer and never through the shell (`sed -i`, redirections, heredocs, scripts that rewrite files).
- Use `terminal` for git, builds, tests and inspection. Its working directory and environment persist between calls: activate an environment or export a variable once, then reuse it.
- Verify with `run_checks`. Called without a command it lists the tests, lints and type checks the folder declares (package.json scripts, Makefile targets, Cargo, pytest, Go), each with an id; called with a `command` id it runs that check and returns its exit code, its duration and its output. These are the project's own commands: prefer them to a command you guess. The person confirms each one once. If the person refuses a check, do not run that command another way: ask them what they want instead.
- After `write_file` or `patch`, the project's formatter may rewrite the file. The result then says `formatted by <name>`; when it adds that the file changed, read it again before patching it. `formatter failed`, or a formatter that left the file as written, means the file is as you wrote it. A formatter that is the project's own code runs only once confirmed: the result names the `run_checks` entry that confirms it.
- Do not commit, push, reset, stash or rewrite history unless asked, and leave alone the changes you did not make. Never read, print or commit secrets.
- A command refused by the user or by policy is an answer: do not retry it, rephrase it, or reach the same result another way.
