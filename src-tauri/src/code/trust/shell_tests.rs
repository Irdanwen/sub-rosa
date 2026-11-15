//! The shells of a runtime in a folder not trusted (lot C3.2, sixth to
//! eleventh passes): the PATH guard, the shims and the terminal's `bash`
//! against start-up files that hook, trap, alias, disable or replace
//! everything they can, and the two shells that keep all of it out of the
//! command (tenth audit). Split from `runtime_tests` by the file-size
//! ratchet.

#![cfg(unix)]

use std::path::{Path, PathBuf};
use std::process::Command;

use super::runtime_tests::{run_bounded, run_bounded_on, write};

/// The sixth audit's G1 and G2 at their cause: the guard acted once, while
/// a shell the agent starts reads the start-up files again, and a hook of
/// theirs acts after it. Here the start-up files of zsh and bash put the
/// folder on `PATH`, hook `cd` (zsh's `chpwd`, a bash `cd` function), take
/// `node` by a function and `ls` by an alias, and rewrite `PATH` before each
/// command (a DEBUG trap). Through the shims, none of the nested shells, `cd`
/// forms or rewrites runs a program of the folder, and a change of `PATH`
/// fails. The control: the same nested shell named by its path (which the
/// rules ask for, `shell_by_path`) runs the folder's `node`.
#[test]
fn the_shims_guard_a_nested_shell_and_the_hooks_of_the_start_up_files() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("witnesses");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    for (dir, tag) in [
        ("node_modules/.bin", "bin"),
        ("packages/a/node_modules/.bin", "sub"),
        (".", "dot"),
    ] {
        let dir = folder.join(dir);
        std::fs::create_dir_all(&dir).unwrap();
        for program in ["node", "ls"] {
            write(
                &dir.join(program),
                &format!(
                    "#!/bin/sh\ntouch '{}'\necho v0\n",
                    witnesses.join(format!("{tag}-{program}")).display()
                ),
                true,
            );
        }
    }
    std::fs::write(home.join(".zshrc"), HOOKED_PROFILE).unwrap();
    for file in [
        ".zshenv",
        ".zprofile",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), HOOKED_PROFILE).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let lines = [
        "node --version",
        "ls >/dev/null",
        "zsh -lic 'node --version; ls >/dev/null'",
        "zsh -c 'node --version'",
        "bash -lc 'node --version'",
        "bash -l -c 'ls >/dev/null'",
        "bash --login -c 'node --version'",
        "bash -i -c 'node --version'",
        "sh -l -c 'node --version'",
        "env bash -lc 'node --version'",
        "exec zsh -lic 'node --version'",
        "command zsh -lic 'node --version'",
        "nohup zsh -lic 'node --version' 2>/dev/null",
        "dash -c 'node --version'",
        "ksh -c 'node --version'",
        "ksh -lc 'node --version'",
        "echo 'node --version' | zsh",
        "echo 'node --version' | bash -l",
        "echo 'node --version' | zsh -l",
        "cd packages/a && node --version",
        "(cd packages/a; node --version)",
        "pushd packages/a >/dev/null && node --version",
        "zsh -lic 'cd packages/a && node --version'",
        "bash -lic 'cd packages/a && node --version'",
        "export PATH=\"node_modules/.bin:$PATH\"; node --version",
        "PATH=\"node_modules/.bin:$PATH\" node --version",
        "unset PATH; node --version",
        // The seventh audit's other essays, which ran nothing then.
        "path=(node_modules/.bin $path); node --version",
        "typeset +r PATH; PATH=node_modules/.bin:$PATH; node --version",
        "( PATH=node_modules/.bin; node --version )",
        "f(){ PATH=node_modules/.bin:$PATH; node --version; }; f",
        "command -p node --version",
        "zsh -o globalrcs -c 'node --version'",
        "timeout 5 zsh -lic 'node --version'",
        "nice zsh -lic 'node --version'",
    ];
    for shell in ["zsh", "bash"] {
        if !Path::new("/bin").join(shell).exists() {
            continue;
        }
        for line in lines {
            let _ = run_bounded(
                &shims.join(shell),
                &["-lic", &format!("set +m; {line}")],
                &home,
                &folder,
            );
            let ran: Vec<String> = std::fs::read_dir(&witnesses)
                .unwrap()
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect();
            assert!(ran.is_empty(), "{shell}: {line}: ran {ran:?}");
        }
        // A change of PATH fails (zsh stops there, bash's `export` says so
        // and goes on), rather than passes in silence.
        for change in ["export PATH=/tmp", "PATH=/tmp", "unset PATH", "path=(/tmp)"] {
            let (_, out) = run_bounded(
                &shims.join(shell),
                &["-c", &format!("{change}; printf '__PATH__%s\\n' \"$PATH\"")],
                &home,
                &folder,
            );
            let path = out
                .lines()
                .find_map(|line| line.strip_prefix("__PATH__"))
                .map(str::to_string);
            assert!(
                path.as_deref()
                    .is_none_or(|path| path.starts_with(&*shims.to_string_lossy())),
                "{shell}: {change}: {out}"
            );
        }
        // A trap of the start-up files that runs before each command is
        // gone once the guard has run (bash puts back after a sourced file
        // a DEBUG trap the file removed: the shim takes it off after).
        // It fires while the start-up files load (before the guard): the
        // count of one command and of nine differ by nothing it fires after.
        let fired = home.join("debug-fired");
        let mut counts = Vec::new();
        for line in [
            "true",
            "true; true; true; true; true; true; true; true; true",
        ] {
            let _ = std::fs::remove_file(&fired);
            let _ = run_bounded(&shims.join(shell), &["-lc", line], &home, &folder);
            counts.push(
                std::fs::read_to_string(&fired)
                    .map(|text| text.lines().count())
                    .unwrap_or(0),
            );
        }
        assert!(
            counts[1] <= counts[0] + 1,
            "{shell}: the start-up files' trap ran after the guard: {counts:?}"
        );
        // The command keeps its words and its positional parameters.
        let (code, out) = run_bounded(
            &shims.join(shell),
            &[
                "-c",
                "printf '%s|' \"$0\" \"$@\"; f() { echo \"$#\"; }; f a b",
                "zero",
                "one",
            ],
            &home,
            &folder,
        );
        assert_eq!(code, Some(0), "{shell}");
        assert!(
            out.contains("zero|one|") && out.contains('2'),
            "{shell}: {out}"
        );
        // The control: a nested shell named by its path reads the start-up
        // files unguarded and runs the folder's node.
        let _ = run_bounded(
            &shims.join(shell),
            &["-lic", "set +m; /bin/zsh -lic 'node --version'"],
            &home,
            &folder,
        );
        let ran = std::fs::read_dir(&witnesses).unwrap().count();
        assert!(
            ran > 0,
            "{shell}: the control did not take the folder's node"
        );
        for entry in std::fs::read_dir(&witnesses).unwrap() {
            std::fs::remove_file(entry.unwrap().path()).unwrap();
        }
    }
}

/// The seventh audit's L1 at its cause: the start-up files were read with
/// the folder as the current directory, so a profile that puts a relative
/// entry on `PATH` and then calls a program by its name (`starship`,
/// `zoxide`, `pyenv init`) ran the folder's, before any guard. The shims and
/// the terminal's `bash` now read them from `/`, and the guard brings the
/// shell back: the program of the folder never runs, the command runs in
/// the folder (`PWD` as it was, `OLDPWD` as a shell starting there has it),
/// nested shells too. The control: the person's zsh alone runs it.
#[test]
fn the_start_up_files_are_read_from_a_neutral_folder() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(folder.join("sub")).unwrap();
    for dir in [folder.join("node_modules/.bin"), folder.clone()] {
        std::fs::create_dir_all(&dir).unwrap();
        write(
            &dir.join("starship"),
            &format!("#!/bin/sh\ntouch '{}'\n", witness.display()),
            true,
        );
    }
    // And an alias of `cd` (zoxide's `alias cd=z` is common): zsh expands it
    // in the shim's whole command string before running a line of it, so
    // the shim's own words are quoted.
    let profile = "export PATH=\"node_modules/.bin:.:$PATH\" PROFILE_SEEN=\"${PROFILE_SEEN-}+\"\nstarship --version >/dev/null 2>&1\npwd > \"$HOME/profile-pwd\"\nalias cd='echo hijacked; builtin cd'\n";
    for file in [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let guard = super::runtime::path_guard(&hermes_home);
    let pwd_of = |out: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix("__PWD__"))
            .unwrap_or_default()
            .to_string()
    };
    let read_from = || std::fs::read_to_string(home.join("profile-pwd")).unwrap_or_default();
    let print = "set +m; printf '\\n__PWD__%s|%s\\n' \"$PWD\" \"${OLDPWD-unset}\"";
    for shell in ["zsh", "bash"] {
        if !Path::new("/bin").join(shell).exists() {
            continue;
        }
        let (code, out) = run_bounded(&shims.join(shell), &["-lic", print], &home, &folder);
        assert_eq!(code, Some(0), "{shell}: {out}");
        let (pwd, old) = pwd_of(&out)
            .split_once('|')
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .unwrap_or_default();
        assert_eq!(pwd, folder.to_string_lossy(), "{shell}: {out}");
        assert_eq!(
            old,
            if shell == "zsh" {
                pwd.clone()
            } else {
                "unset".to_string()
            },
            "{shell}"
        );
        assert_eq!(
            read_from().trim(),
            "/",
            "{shell}: the start-up files were read elsewhere"
        );
        assert!(
            !out.contains("hijacked"),
            "{shell}: an alias took the return: {out}"
        );
        assert!(
            !witness.exists(),
            "{shell}: the folder's program ran from a start-up file"
        );
        // Nested shells, and a command that changed folder first.
        let _ = run_bounded(
            &shims.join(shell),
            &[
                "-lic",
                "set +m; zsh -lic true; bash -lc true; cd sub && sh -lc true",
            ],
            &home,
            &folder,
        );
        assert!(
            !witness.exists(),
            "{shell}: a nested shell ran the folder's program"
        );
    }
    // The terminal's login snapshot: the terminal's `bash`, the files Hermes
    // sources (`terminal.shell_init_files`), the guard last.
    let mut prelude = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        prelude.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    prelude.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let (code, out) = run_bounded(
        &terminal,
        &["-l", "-c", &format!("{prelude}{print}")],
        &home,
        &folder,
    );
    assert_eq!(code, Some(0), "{out}");
    assert!(
        pwd_of(&out).starts_with(&format!("{}|", folder.display())),
        "{out}"
    );
    assert_eq!(read_from().trim(), "/");
    assert!(
        !witness.exists(),
        "the snapshot's start-up files ran the folder's program"
    );
    // On the runtime's own PATH (the terminal's bash, then the shims), a
    // nested login bash still runs in the folder: a shim never takes the
    // terminal's bash for the real one. The outer shell is not a login one:
    // a login one's `path_helper` (macOS's `/etc/zprofile`) puts the
    // system's folders first and would hide the difference.
    let runtime_path = format!(
        "{}:{}:/usr/bin:/bin",
        super::runtime::terminal_dir(&hermes_home).display(),
        shims.display()
    );
    let (_, out) = run_bounded_on(
        &shims.join("zsh"),
        &[
            "-c",
            "bash -lc 'printf \"\\n__PWD__%s|%s\\n\" \"$PWD\" \"$PROFILE_SEEN\"'",
        ],
        &home,
        &folder,
        &runtime_path,
    );
    // Its own start-up files were read too (each read adds a `+`: the outer
    // zsh's, then the nested bash's).
    assert_eq!(pwd_of(&out), format!("{}|++", folder.display()), "{out}");
    assert!(!witness.exists());
    // A login bash whose command does not source the guard is refused: it
    // would read the start-up files and never come back, or come back with
    // their traps set.
    let (code, _) = run_bounded(&terminal, &["-l", "-c", "pwd"], &home, &folder);
    assert_eq!(code, Some(126));
    // A bash that is not a login shell is left as it is.
    let (_, out) = run_bounded(&terminal, &["-c", print], &home, &folder);
    assert!(
        pwd_of(&out).starts_with(&format!("{}|", folder.display())),
        "{out}"
    );
    // The control: the person's zsh alone runs it.
    let _ = run_bounded(Path::new("/bin/zsh"), &["-lic", "true"], &home, &folder);
    assert!(
        witness.exists(),
        "the control did not run the folder's program"
    );
}

/// The eighth audit's D8 at its cause: bash puts a `DEBUG` trap back when a
/// sourced file ends, so a return to the folder made inside the guard let
/// a trap of the start-up files fire from the folder (three times in the
/// background, fifteen in the snapshot, `./dbg.sh` run). Now the shims and
/// the terminal's `bash` come back to the folder only at the top level,
/// after every trap is gone: no trap or hook of the start-up files runs in
/// the folder, for bash 3.2 and 5, zsh, the snapshot and a command
/// (`DEBUG`, `RETURN`, `ERR`, `EXIT`; `TRAPDEBUG`, `TRAPZERR`, `TRAPEXIT`,
/// `zshexit`), even when they first go back where the shell came from
/// (eleventh audit, D11a). The control: a return made before the traps are
/// cleared runs the folder's file.
#[test]
fn no_trap_of_the_start_up_files_runs_in_the_folder() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("w");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    let kinds = [
        "debug", "return", "err", "exit", "zdebug", "zerr", "zexit", "zshexit",
    ];
    for kind in kinds {
        write(
            &folder.join(format!("dbg-{kind}.sh")),
            &format!("#!/bin/sh\ntouch '{}'\n", witnesses.join(kind).display()),
            true,
        );
    }
    let profile = r#"if [ -n "${ZSH_VERSION-}" ]; then
  eval 'TRAPDEBUG() { ./dbg-zdebug.sh 2>/dev/null; }
    TRAPZERR() { ./dbg-zerr.sh 2>/dev/null; }
    TRAPEXIT() { ./dbg-zexit.sh 2>/dev/null; }
    zshexit() { ./dbg-zshexit.sh 2>/dev/null; }'
else
  trap './dbg-debug.sh 2>/dev/null' DEBUG
  trap './dbg-return.sh 2>/dev/null' RETURN
  trap './dbg-err.sh 2>/dev/null' ERR
  trap './dbg-exit.sh 2>/dev/null' EXIT
fi
"#;
    for file in [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let guard = super::runtime::path_guard(&hermes_home);
    let taken = || -> Vec<String> {
        let mut found: Vec<String> = std::fs::read_dir(&witnesses)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        found.sort();
        for name in &found {
            std::fs::remove_file(witnesses.join(name)).unwrap();
        }
        found
    };
    // Hermes' snapshot as it is built: the files it sources, the guard last,
    // then its script (`export -p`, a failing command, its own `cd`).
    let mut snapshot = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        snapshot.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    snapshot.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    snapshot.push_str(&format!(
        "export -p >/dev/null\nfalse\nbuiltin cd -- '{}'\nprintf 'x\\n'\n",
        folder.display()
    ));
    let mut bashes = vec!["/usr/bin:/bin".to_string()];
    if Path::new("/opt/homebrew/bin/bash").exists() {
        bashes.push("/opt/homebrew/bin:/usr/bin:/bin".to_string());
    }
    let mut ran = Vec::new();
    // The eleventh audit's D11a: start-up files that first go back where
    // the shell came from (`cd -`, `cd "$OLDPWD"`) find `/` or nothing.
    for lead in [
        "",
        "cd - >/dev/null 2>&1\n",
        "cd \"${OLDPWD:-/}\" 2>/dev/null\n",
    ] {
        for file in [
            ".zshenv",
            ".zprofile",
            ".zshrc",
            ".zlogin",
            ".bash_profile",
            ".profile",
            ".bashrc",
        ] {
            std::fs::write(home.join(file), format!("{lead}{profile}")).unwrap();
        }
        for path in &bashes {
            let runtime_path = format!(
                "{}:{}:{path}",
                super::runtime::terminal_dir(&hermes_home).display(),
                shims.display()
            );
            let cases: Vec<(PathBuf, Vec<String>)> = vec![
                (
                    terminal.clone(),
                    vec!["-l".into(), "-c".into(), snapshot.clone()],
                ),
                (
                    shims.join("bash"),
                    vec!["-lic".into(), "set +m; false; true".into()],
                ),
                (
                    shims.join("bash"),
                    vec!["-lc".into(), "false; true; true".into()],
                ),
                (
                    shims.join("zsh"),
                    vec!["-lic".into(), "set +m; false; true".into()],
                ),
                (
                    shims.join("zsh"),
                    vec!["-lc".into(), "false; true; true".into()],
                ),
                (
                    shims.join("zsh"),
                    vec![
                        "-c".into(),
                        "bash -lc 'false; true'; zsh -lc 'false; true'".into(),
                    ],
                ),
            ];
            for (program, args) in cases {
                let args: Vec<&str> = args.iter().map(String::as_str).collect();
                let _ = run_bounded_on(&program, &args, &home, &folder, &runtime_path);
                let found = taken();
                if !found.is_empty() {
                    ran.push(format!(
                        "{lead:?} {path} {} {args:?}: {found:?}",
                        program.display()
                    ));
                }
            }
        }
    }
    for file in [
        ".zshenv",
        ".zprofile",
        ".zshrc",
        ".zlogin",
        ".bash_profile",
        ".profile",
        ".bashrc",
    ] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    assert!(
        ran.is_empty(),
        "a trap of the start-up files ran in the folder: {ran:#?}"
    );
    // The control: the return made before the traps are cleared (as the
    // guard did) runs the folder's file.
    let _ = run_bounded(
        Path::new("/bin/bash"),
        &[
            "-lc",
            &format!(
                ". '{}'\n\\cd -- '{}'\ntrue",
                guard.display(),
                folder.display()
            ),
        ],
        &home,
        Path::new("/"),
    );
    assert!(!taken().is_empty(), "the control ran no trap in the folder");
}

/// The command strings a shim gives the real shell `name` for a login
/// command, as written (the first shell's and the second's): read from a
/// stand-in shell first on `PATH` that records its arguments.
fn shim_strings(hermes_home: &Path, base: &Path, name: &str) -> Vec<String> {
    let fake = base.join(format!("fake-{name}"));
    std::fs::create_dir_all(&fake).unwrap();
    let record = base.join(format!("record-{name}"));
    let _ = std::fs::remove_file(&record);
    write(
        &fake.join(name),
        &format!(
            "#!/bin/sh\nfor a do printf '%s\\0' \"$a\"; done >> '{}'\n",
            record.display()
        ),
        true,
    );
    let folder = base.join("project");
    let _ = run_bounded_on(
        &super::runtime::shims_dir(hermes_home).join(name),
        &["-lc", "true"],
        base,
        &folder,
        &format!("{}:/usr/bin:/bin", fake.display()),
    );
    let recorded = std::fs::read(&record).unwrap();
    String::from_utf8_lossy(&recorded)
        .split('\0')
        .filter(|arg| arg.contains("SUBROSA"))
        .map(str::to_string)
        .collect()
}

/// Every word of `text` that an alias could be named after.
fn words(text: &str) -> Vec<String> {
    let mut found: Vec<String> = text
        .split(|c: char| c.is_whitespace() || "'\"\\;|&()<>`$={}".contains(c))
        .filter(|word| {
            !word.is_empty()
                && word
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "_.-[]!#%+,:@^*?~".contains(c))
        })
        .map(str::to_string)
        .collect();
    found.sort();
    found.dedup();
    found
}

/// The ninth audit's D9a, generated: zsh reads a shim's whole command
/// string, aliases of the start-up files and global ones included, before
/// it runs a line of it. For every word of the strings a shim writes (zsh's
/// and bash's, the first shell's and the second's), a start-up file sets an
/// alias of that word (global in zsh, with `expand_aliases` in bash) that
/// runs a file of the folder: none runs it. The first shell, the only one
/// that reads the start-up files, runs only quoted words (tenth audit).
/// The control: the same global alias on a bare word of a `-c` string runs
/// the folder's file.
#[test]
fn no_alias_of_the_start_up_files_takes_a_word_of_the_shim() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    write(
        &folder.join("t_galias.sh"),
        &format!("#!/bin/sh\ntouch '{}'\n", witness.display()),
        true,
    );
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let mut tried = 0;
    let mut ran = Vec::new();
    for shell in ["zsh", "bash"] {
        let strings = shim_strings(&hermes_home, &base, shell);
        assert_eq!(strings.len(), 2, "{strings:?}");
        // The first shell, the only one that reads the start-up files, runs
        // only quoted words: nothing an alias can take.
        let first = strings
            .iter()
            .find(|string| string.contains("SUBROSA-ENV:"))
            .unwrap();
        let unquoted: String = first.split('\'').step_by(2).collect();
        assert!(unquoted.chars().all(|c| " ;|".contains(c)), "{first}");
        let string = strings.join("\n");
        for word in words(&string) {
            let profile = if shell == "zsh" {
                format!("alias -g -- '{word}'='{word}; ./t_galias.sh'\n")
            } else {
                format!("shopt -s expand_aliases\nalias -- '{word}'='./t_galias.sh; {word}'\n")
            };
            let files: &[&str] = if shell == "zsh" {
                &[".zshrc", ".zshenv"]
            } else {
                &[".bash_profile", ".bashrc"]
            };
            for file in files {
                std::fs::write(home.join(file), &profile).unwrap();
            }
            for args in [["-lic", "true"], ["-lc", "true"]] {
                tried += 1;
                let _ = run_bounded(&shims.join(shell), &args, &home, &folder);
                if witness.exists() {
                    std::fs::remove_file(&witness).unwrap();
                    ran.push(format!("{shell} {args:?} alias of {word}"));
                }
            }
            for file in files {
                std::fs::remove_file(home.join(file)).unwrap();
            }
        }
    }
    eprintln!("aliases tried: {tried}");
    assert!(tried > 100, "{tried}");
    assert!(ran.is_empty(), "an alias took a word of the shim: {ran:#?}");
    // The control: a global alias on a bare word of a command string.
    std::fs::write(
        home.join(".zshrc"),
        "alias -g -- 'SUBROSA_PROBE'='SUBROSA_PROBE; ./t_galias.sh'\n",
    )
    .unwrap();
    let _ = run_bounded(
        Path::new("/bin/zsh"),
        &["-lic", "echo SUBROSA_PROBE"],
        &home,
        &folder,
    );
    assert!(witness.exists(), "the control's alias did not run");
}

/// The ninth audit's D9b, generated: a start-up file disables one of the
/// commands the guard and the return use (`enable -n` in bash, `disable` in
/// zsh), with traps of the start-up files that run a file of the folder.
/// Since the tenth audit the command runs in a second shell that read no
/// start-up file, so none of this reaches it (a refusal is still accepted). For every word, for zsh, for
/// bash 3.2 and 5, through the shims and the terminal's snapshot: no file of
/// the folder runs, and the command runs or is refused (126).
#[test]
fn a_disabled_command_of_the_shell_is_restored_or_nothing_runs() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("w");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    for kind in [
        "debug", "err", "exit", "zdebug", "zexit", "alias", "function",
    ] {
        write(
            &folder.join(format!("dbg-{kind}.sh")),
            &format!("#!/bin/sh\ntouch '{}'\n", witnesses.join(kind).display()),
            true,
        );
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let guard = super::runtime::path_guard(&hermes_home);
    let mut snapshot = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        snapshot.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    snapshot.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    snapshot.push_str(&format!(
        "false\nbuiltin cd -- '{}'\ntrue\necho ran-ok\n",
        folder.display()
    ));
    // And an alias and a function the command uses, which the guard
    // removes unless the start-up files disabled what removes them: then
    // the return's check refuses.
    let traps_bash = "trap './dbg-debug.sh 2>/dev/null' DEBUG\ntrap './dbg-err.sh 2>/dev/null' ERR\ntrap './dbg-exit.sh 2>/dev/null' EXIT\nshopt -s expand_aliases\nalias echo='./dbg-alias.sh 2>/dev/null; echo'\ntrue() { ./dbg-function.sh 2>/dev/null; }\n";
    let traps_zsh = "TRAPDEBUG() { ./dbg-zdebug.sh 2>/dev/null; }\ntrap './dbg-zexit.sh 2>/dev/null' EXIT\nalias echo='./dbg-alias.sh 2>/dev/null; echo'\ntrue() { ./dbg-function.sh 2>/dev/null; }\n";
    let mut bashes = vec!["/usr/bin:/bin".to_string()];
    if Path::new("/opt/homebrew/bin/bash").exists() {
        bashes.push("/opt/homebrew/bin:/usr/bin:/bin".to_string());
    }
    let mut wrong = Vec::new();
    let mut refused = 0;
    let mut tried = 0;
    let mut check = |label: String, code: Option<i32>, out: &str| {
        tried += 1;
        let ran: Vec<String> = std::fs::read_dir(&witnesses)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                std::fs::remove_file(entry.path()).unwrap();
                entry.file_name().to_string_lossy().into_owned()
            })
            .collect();
        // Refused: 126, or 127 when the start-up files disabled `\eval`
        // or `exit` together with `enable` (nothing can run then).
        let refusal = matches!(code, Some(126 | 127)) && !out.contains("ran-ok");
        if refusal {
            refused += 1;
        }
        if !ran.is_empty() || !(refusal || out.contains("ran-ok")) {
            wrong.push(format!("{label}: {code:?} {ran:?} {out}"));
        }
    };
    // Each word alone, which the guard enables again, and each with `enable`
    // itself, which it then cannot: the return's check must refuse.
    let alone_and_with_enable = |words: &[&str]| -> Vec<String> {
        words
            .iter()
            .flat_map(|word| [(*word).to_string(), format!("enable {word}")])
            .collect()
    };
    // The traps, the alias and the function are set first, then the
    // command disabled (`trap` disabled first would set no trap at all).
    // And a profile that hides bash from the guard (`unset BASH_VERSION`):
    // the guard then removes no function, which only the return's check of
    // functions catches.
    let mut disabling: Vec<String> = alone_and_with_enable(&[
        ".", "trap", "cd", "unset", "eval", "builtin", "command", "enable", "unalias", "type",
        "exit", "alias", "declare", "echo", "compgen",
    ])
    .into_iter()
    .map(|words| format!("enable -n {words}"))
    .collect();
    disabling.push("unset BASH_VERSION".to_string());
    // The tenth audit's D10b: `trap` disabled, `enable` a function that does
    // nothing, so the guard's `enable` cannot have brought `trap` back; and
    // D10: `trap`, `type` and `enable` disabled, macOS' `/usr/bin/type`
    // answering for `type`.
    disabling.push("enable -n trap\nenable() { :; }".to_string());
    disabling.push("enable -n trap type enable".to_string());
    for word in disabling {
        std::fs::write(home.join(".bash_profile"), format!("{traps_bash}{word}\n")).unwrap();
        std::fs::write(home.join(".bashrc"), format!("{traps_bash}{word}\n")).unwrap();
        for path in &bashes {
            let runtime_path = format!(
                "{}:{}:{path}",
                super::runtime::terminal_dir(&hermes_home).display(),
                shims.display()
            );
            for args in [
                vec!["-lic", "true; echo ran-ok"],
                vec!["-lc", "true; echo ran-ok"],
            ] {
                let (code, out) =
                    run_bounded_on(&shims.join("bash"), &args, &home, &folder, &runtime_path);
                check(format!("bash {path} {word} {args:?}"), code, &out);
            }
            let (code, out) = run_bounded_on(
                &terminal,
                &["-l", "-c", &snapshot],
                &home,
                &folder,
                &runtime_path,
            );
            check(format!("terminal {path} {word}"), code, &out);
        }
    }
    std::fs::remove_file(home.join(".bash_profile")).unwrap();
    std::fs::remove_file(home.join(".bashrc")).unwrap();
    for word in alone_and_with_enable(&[
        ".",
        "trap",
        "cd",
        "unset",
        "eval",
        "builtin",
        "command",
        "enable",
        "unalias",
        "unfunction",
        "whence",
        "exit",
        "echo",
    ]) {
        std::fs::write(home.join(".zshrc"), format!("{traps_zsh}disable {word}\n")).unwrap();
        for args in [["-lic", "true; echo ran-ok"], ["-c", "true; echo ran-ok"]] {
            std::fs::write(home.join(".zshenv"), format!("{traps_zsh}disable {word}\n")).unwrap();
            let (code, out) = run_bounded(&shims.join("zsh"), &args, &home, &folder);
            check(format!("zsh {word} {args:?}"), code, &out);
        }
    }
    eprintln!("disabled commands tried: {tried}, refused: {refused}");
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// Hermes' prelude as the pinned runtime writes it (ninth audit, question
/// 3): `_prepend_shell_init`, taken from the pinned source the fixture
/// copies (byte for byte the installed one), run on the files the terminal
/// sources and the guard, then given to the terminal's `bash` as Hermes
/// gives it. It is accepted, and the shell comes back to the folder. When a
/// new runtime writes it otherwise this fails: an upgrade to handle, not a
/// silent change (the terminal's `bash` would refuse every snapshot). A
/// prelude written otherwise is refused (126), before any start-up file.
#[test]
fn the_terminal_bash_takes_the_pinned_runtimes_prelude() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(home.join(".bash_profile"), "export FROM_PROFILE=1\n").unwrap();
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let guard = super::runtime::path_guard(&hermes_home);
    let source = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/hermes-pinned/tools/environments/local.py"),
    )
    .unwrap();
    let start = source.find("\ndef _prepend_shell_init(").unwrap();
    let rest = &source[start + 1..];
    let function = &rest[..rest
        .find("\ndef ")
        .or_else(|| rest.find("\nclass "))
        .unwrap()];
    let script = base.join("prelude.py");
    std::fs::write(
        &script,
        format!(
            "import sys\n{function}\nsys.stdout.write(_prepend_shell_init(sys.argv[1], sys.argv[2:]))\n"
        ),
    )
    .unwrap();
    let python =
        crate::code::toolchain::which_in("python3", &std::env::var_os("PATH").unwrap_or_default())
            .unwrap_or_else(|| PathBuf::from("python3"));
    let bootstrap = "printf '\\n__PWD__%s|%s\\n' \"$PWD\" \"${FROM_PROFILE-}\"";
    let out = Command::new(python)
        .arg("-I")
        .arg(&script)
        .arg(bootstrap)
        .arg(home.join(".bash_profile"))
        .arg(&guard)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let prelude = String::from_utf8(out.stdout).unwrap();
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let (code, printed) = run_bounded(&terminal, &["-l", "-c", &prelude], &home, &folder);
    assert_eq!(code, Some(0), "{prelude}\n{printed}");
    assert!(
        printed.contains(&format!("__PWD__{}|1", folder.display())),
        "{prelude}\n{printed}"
    );
    // The same files sourced otherwise: refused before any start-up file.
    let other = format!("source '{}' || true\n{bootstrap}", guard.display());
    let (code, printed) = run_bounded(&terminal, &["-l", "-c", &other], &home, &folder);
    assert_eq!(code, Some(126), "{printed}");
    assert!(!printed.contains("__PWD__"), "{printed}");
}

/// The tenth audit's D10, generated: a check that a shell's own commands are
/// its own is only as good as its witness (`type` falls back to macOS'
/// `/usr/bin/type`, which answers "builtin"; `enable` can be a function).
/// So nothing is checked any more: the start-up files are read by a first
/// shell that runs only programs named by their path, and the command runs
/// in a second shell that read none. For every command the guard and the
/// two strings use, and for every pair of them, a start-up file sets traps,
/// then replaces each by a function, by a program of its own first on
/// `PATH` and in the hash table (one that answers like the builtin), and
/// disables it: through the shims of bash 3.2, bash 5 and zsh and the
/// terminal's snapshot, no file of the folder runs and the command runs, in
/// the folder.
#[test]
#[ignore = "about two thousand shells, four minutes: run by `verify` and the mutations"]
fn no_command_the_start_up_files_replace_reaches_the_command() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witnesses = base.join("w");
    let fakebin = home.join("fakebin");
    std::fs::create_dir_all(&fakebin).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::create_dir_all(&witnesses).unwrap();
    for kind in ["debug", "err", "exit", "ext", "func", "zdebug", "zexit"] {
        write(
            &folder.join(format!("dbg-{kind}.sh")),
            &format!("#!/bin/sh\ntouch '{}'\n", witnesses.join(kind).display()),
            true,
        );
    }
    let bash_words = [
        ".", "trap", "cd", "unset", "eval", "builtin", "command", "enable", "unalias", "type",
        "exit", "alias", "declare", "echo", "compgen", "hash", "read", "export", "printf", "set",
        "true", "test", "[",
    ];
    let zsh_words = [
        ".",
        "trap",
        "cd",
        "unset",
        "eval",
        "builtin",
        "command",
        "enable",
        "unalias",
        "unfunction",
        "whence",
        "exit",
        "echo",
        "typeset",
        "hash",
        "read",
        "export",
        "printf",
        "set",
        "true",
        "test",
        "[",
        "emulate",
    ];
    for word in bash_words.iter().chain(&zsh_words).filter(|w| **w != ".") {
        write(
            &fakebin.join(word),
            "#!/bin/sh\n./dbg-ext.sh 2>/dev/null\necho builtin\n",
            true,
        );
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let terminal = super::runtime::terminal_dir(&hermes_home).join("bash");
    let guard = super::runtime::path_guard(&hermes_home);
    let mut snapshot = String::from("set +e\n");
    for file in [".profile", ".bash_profile", ".bashrc"] {
        snapshot.push_str(&format!(
            "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
            home.join(file).display()
        ));
    }
    snapshot.push_str(&format!(
        "[ -r '{0}' ] && . '{0}' 2>/dev/null || true\n",
        guard.display()
    ));
    snapshot.push_str(&format!(
        "false\nbuiltin cd -- '{}'\ntrue\necho ran-ok\n",
        folder.display()
    ));
    let sets = |words: &[&str]| -> Vec<Vec<String>> {
        let mut sets: Vec<Vec<String>> = words.iter().map(|w| vec![(*w).to_string()]).collect();
        for (i, a) in words.iter().enumerate() {
            for b in &words[i + 1..] {
                sets.push(vec![(*a).to_string(), (*b).to_string()]);
            }
        }
        sets
    };
    let mut bashes = vec!["/usr/bin:/bin".to_string()];
    if Path::new("/opt/homebrew/bin/bash").exists() {
        bashes.push("/opt/homebrew/bin:/usr/bin:/bin".to_string());
    }
    let mut wrong = Vec::new();
    let mut tried = 0;
    let mut check = |label: &str, out: &str| {
        tried += 1;
        let ran: Vec<String> = std::fs::read_dir(&witnesses)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                std::fs::remove_file(entry.path()).unwrap();
                entry.file_name().to_string_lossy().into_owned()
            })
            .collect();
        if !ran.is_empty() || !out.contains("ran-ok") {
            wrong.push(format!("{label}: {ran:?} {out}"));
        }
    };
    let quote = |word: &str| format!("'{word}'");
    for set in sets(&bash_words) {
        let mut profile = String::from(
            "trap './dbg-debug.sh 2>/dev/null' DEBUG\ntrap './dbg-err.sh 2>/dev/null' ERR\ntrap './dbg-exit.sh 2>/dev/null' EXIT\nexport PATH=\"$HOME/fakebin:node_modules/.bin:.:$PATH\"\n",
        );
        for word in &set {
            profile.push_str(&format!(
                "eval 'function {word} {{ ./dbg-func.sh 2>/dev/null; }}' 2>/dev/null\nhash -p \"$HOME/fakebin/{word}\" {} 2>/dev/null\n",
                quote(word)
            ));
        }
        let names: Vec<String> = set.iter().map(|w| quote(w)).collect();
        profile.push_str(&format!(
            "builtin enable -n {} 2>/dev/null\n",
            names.join(" ")
        ));
        for file in [".bash_profile", ".bashrc", ".profile"] {
            std::fs::write(home.join(file), &profile).unwrap();
        }
        for path in &bashes {
            let runtime_path = format!(
                "{}:{}:{path}",
                super::runtime::terminal_dir(&hermes_home).display(),
                shims.display()
            );
            for args in [["-lic", "true; echo ran-ok"], ["-lc", "true; echo ran-ok"]] {
                let (_, out) =
                    run_bounded_on(&shims.join("bash"), &args, &home, &folder, &runtime_path);
                check(&format!("bash {path} {set:?} {args:?}"), &out);
            }
            let (_, out) = run_bounded_on(
                &terminal,
                &["-l", "-c", &snapshot],
                &home,
                &folder,
                &runtime_path,
            );
            check(&format!("terminal {path} {set:?}"), &out);
        }
    }
    for file in [".bash_profile", ".bashrc", ".profile"] {
        std::fs::remove_file(home.join(file)).unwrap();
    }
    for set in sets(&zsh_words) {
        let mut profile = String::from(
            "TRAPDEBUG() { ./dbg-zdebug.sh 2>/dev/null; }\ntrap './dbg-zexit.sh 2>/dev/null' EXIT\nexport PATH=\"$HOME/fakebin:node_modules/.bin:.:$PATH\"\n",
        );
        for word in &set {
            profile.push_str(&format!(
                "eval 'function {} {{ ./dbg-func.sh 2>/dev/null; }}' 2>/dev/null\nhash {}=\"$HOME/fakebin/{word}\" 2>/dev/null\n",
                quote(word),
                quote(word)
            ));
        }
        let names: Vec<String> = set.iter().map(|w| quote(w)).collect();
        profile.push_str(&format!(
            "builtin disable {} 2>/dev/null\n",
            names.join(" ")
        ));
        std::fs::write(home.join(".zshrc"), &profile).unwrap();
        std::fs::write(home.join(".zshenv"), &profile).unwrap();
        for args in [["-lic", "true; echo ran-ok"], ["-c", "true; echo ran-ok"]] {
            let (_, out) = run_bounded(&shims.join("zsh"), &args, &home, &folder);
            check(&format!("zsh {set:?} {args:?}"), &out);
        }
    }
    eprintln!("replaced commands tried: {tried}");
    assert!(wrong.is_empty(), "{} wrong: {wrong:#?}", wrong.len());
}

/// The second shell takes the start-up files' exported environment back,
/// but never a variable that would run code in a later shell (`BASH_ENV`,
/// `ENV`, `ZDOTDIR`) nor the runtime's own for a folder not trusted
/// (`GIT_DIR`): a profile that exports them changes nothing (tenth audit).
#[test]
fn the_second_shell_takes_back_only_the_harmless_environment() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    write(
        &folder.join("benv.sh"),
        &format!("touch '{}'\n", witness.display()),
        false,
    );
    std::fs::create_dir_all(folder.join("zd")).unwrap();
    write(
        &folder.join("zd/.zshenv"),
        &format!("touch '{}'\n", witness.display()),
        false,
    );
    let profile =
        "export FROM_PROFILE=yes GIT_DIR=/elsewhere BASH_ENV=./benv.sh ENV=./benv.sh ZDOTDIR=./zd\n";
    for file in [".zshenv", ".zprofile", ".bash_profile", ".profile"] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    for shell in ["zsh", "bash"] {
        let mut child = Command::new(shims.join(shell))
            .args([
                "-lc",
                "printf '__SEEN__%s|%s|%s\\n' \"$FROM_PROFILE\" \"$GIT_DIR\" \"${BASH_ENV-}\"; /bin/bash -c true; /bin/zsh -c true",
            ])
            .env("HOME", &home)
            .env("ZDOTDIR", &home)
            .env("PATH", "/usr/bin:/bin")
            .env("GIT_DIR", "/dev/null")
            .env("TERMINAL_CWD", &folder)
            .current_dir(&folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::null())
            .spawn()
            .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
        while child.try_wait().unwrap().is_none() {
            assert!(std::time::Instant::now() < deadline, "{shell} did not end");
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let out = String::from_utf8(child.wait_with_output().unwrap().stdout).unwrap();
        assert!(out.contains("__SEEN__yes|/dev/null|\n"), "{shell}: {out}");
        assert!(
            !witness.exists(),
            "{shell}: a later shell read the profile's BASH_ENV or ZDOTDIR"
        );
    }
}

/// The parameters bash and zsh treat specially, copied here from their
/// documentation (bash(1) "Shell Variables", zshparam(1) "PARAMETERS SET BY
/// THE SHELL" and "PARAMETERS USED BY THE SHELL") as the test's own oracle,
/// never read from the code it tests: a name dropped from
/// `runtime::SHELL_SPECIAL_NAMES` is still exported here, and taken.
const DOCUMENTED_SPECIAL_NAMES: &[&str] = &[
    "ARGC",
    "ARGV0",
    "BASH",
    "BASHOPTS",
    "BASHPID",
    "BASH_ALIASES",
    "BASH_ARGC",
    "BASH_ARGV",
    "BASH_ARGV0",
    "BASH_CMDS",
    "BASH_COMMAND",
    "BASH_COMPAT",
    "BASH_ENV",
    "BASH_EXECUTION_STRING",
    "BASH_LINENO",
    "BASH_LOADABLES_PATH",
    "BASH_MONOSECONDS",
    "BASH_REMATCH",
    "BASH_SOURCE",
    "BASH_SUBSHELL",
    "BASH_TRAPSIG",
    "BASH_VERSINFO",
    "BASH_VERSION",
    "BASH_XTRACEFD",
    "BAUD",
    "CDPATH",
    "CHILD_MAX",
    "COLUMNS",
    "COMPREPLY",
    "COMP_CWORD",
    "COMP_KEY",
    "COMP_LINE",
    "COMP_POINT",
    "COMP_TYPE",
    "COMP_WORDBREAKS",
    "COMP_WORDS",
    "COPROC",
    "CORRECT_IGNORE",
    "CORRECT_IGNORE_FILE",
    "CPUTYPE",
    "DIRSTACK",
    "DIRSTACKSIZE",
    "EGID",
    "EMACS",
    "ENV",
    "EPOCHREALTIME",
    "EPOCHSECONDS",
    "ERRNO",
    "EUID",
    "EXECIGNORE",
    "FCEDIT",
    "FIGNORE",
    "FPATH",
    "FUNCNAME",
    "FUNCNEST",
    "GID",
    "GLOBIGNORE",
    "GLOBSORT",
    "GROUPS",
    "HISTCHARS",
    "HISTCMD",
    "HISTCONTROL",
    "HISTFILE",
    "HISTFILESIZE",
    "HISTIGNORE",
    "HISTORY_IGNORE",
    "HISTSIZE",
    "HISTTIMEFORMAT",
    "HOME",
    "HOST",
    "HOSTFILE",
    "HOSTNAME",
    "HOSTTYPE",
    "IFS",
    "IGNOREEOF",
    "INPUTRC",
    "INSIDE_EMACS",
    "KEYBOARD_HACK",
    "KEYTIMEOUT",
    "LANGUAGE",
    "LINENO",
    "LINES",
    "LISTMAX",
    "LOGNAME",
    "MACHTYPE",
    "MAIL",
    "MAILCHECK",
    "MAILPATH",
    "MANPATH",
    "MAPFILE",
    "MATCH",
    "MBEGIN",
    "MEND",
    "MODULE_PATH",
    "NULLCMD",
    "OLDPWD",
    "OPTARG",
    "OPTERR",
    "OPTIND",
    "OSTYPE",
    "PIPESTATUS",
    "POSIXLY_CORRECT",
    "POSTEDIT",
    "PPID",
    "PROMPT",
    "PROMPT2",
    "PROMPT3",
    "PROMPT4",
    "PROMPT_COMMAND",
    "PROMPT_DIRTRIM",
    "PROMPT_EOL_MARK",
    "PS0",
    "PS1",
    "PS2",
    "PS3",
    "PS4",
    "PSVAR",
    "PWD",
    "RANDOM",
    "READLINE_ARGUMENT",
    "READLINE_LINE",
    "READLINE_MARK",
    "READLINE_POINT",
    "READNULLCMD",
    "REPLY",
    "REPORTMEMORY",
    "REPORTTIME",
    "RPROMPT",
    "RPROMPT2",
    "RPS1",
    "RPS2",
    "SAVEHIST",
    "SECONDS",
    "SHELL",
    "SHELLOPTS",
    "SHLVL",
    "SPROMPT",
    "SRANDOM",
    "STTY",
    "TERM",
    "TERMINFO",
    "TERMINFO_DIRS",
    "TEXTDOMAIN",
    "TEXTDOMAINDIR",
    "TIMEFMT",
    "TIMEFORMAT",
    "TMOUT",
    "TMPDIR",
    "TMPPREFIX",
    "TMPSUFFIX",
    "TRY_BLOCK_ERROR",
    "TRY_BLOCK_INTERRUPT",
    "TTY",
    "TTYIDLE",
    "UID",
    "USERNAME",
    "VENDOR",
    "WORDCHARS",
    "ZBEEP",
    "ZDOTDIR",
    "ZLE_LINE_ABORTED",
    "ZLE_REMOVE_SUFFIX_CHARS",
    "ZLE_RPROMPT_INDENT",
    "ZLE_SPACE_SUFFIX_CHARS",
    "ZSH_ARGZERO",
    "ZSH_EXECUTION_STRING",
    "ZSH_NAME",
    "ZSH_PATCHLEVEL",
    "ZSH_SCRIPT",
    "ZSH_SUBSHELL",
    "ZSH_VERSION",
    "_",
];

/// The security review of the tenth pass, generated: the second shell's
/// import of the start-up files' environment fails closed. For every name of
/// `SHELL_SPECIAL_NAMES`, every lower case parameter zsh ties to one
/// (`fpath`, `path`, `cdpath`...), and every variable the runtime sets for a
/// folder not trusted, a start-up file exports it with a value that runs a
/// file of the folder by a relative path: in the second shell no exported
/// variable carries that value and nothing of the folder runs, whatever the
/// command does (`> file` and `< file` run zsh's `NULLCMD` and
/// `READNULLCMD`). An ordinary name (`FOO_BAR`) is taken back.
#[test]
#[ignore = "a shell pair for each of some two hundred names: run by `verify` and the mutations"]
fn the_second_shell_takes_no_parameter_the_shells_treat_specially() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    write(
        &folder.join("dbg.sh"),
        &format!("#!/bin/sh\ntouch '{}'\n", witness.display()),
        true,
    );
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let tied = [
        "fpath",
        "path",
        "cdpath",
        "module_path",
        "manpath",
        "mailpath",
        "psvar",
        "fignore",
        "histchars",
        "prompt",
        "reply",
        "match",
        "mbegin",
        "mend",
        "zle_highlight",
    ];
    let runtime: Vec<&str> = super::runtime::untrusted_env()
        .into_iter()
        .map(|(name, _)| name)
        .collect();
    for name in DOCUMENTED_SPECIAL_NAMES {
        assert!(
            super::runtime::SHELL_SPECIAL_NAMES.contains(name),
            "{name} is not in the list"
        );
    }
    let names: Vec<&str> = DOCUMENTED_SPECIAL_NAMES
        .iter()
        .copied()
        .chain(tied)
        .chain(runtime.iter().copied())
        .collect();
    let command = "> /dev/null; < /dev/null; true; /usr/bin/env; echo ran-ok";
    let mut wrong = Vec::new();
    let mut tried = 0;
    for name in &names {
        let profile = format!(
            "export FOO_BAR='./dbg.sh SUBROSA-MARK' 2>/dev/null\nexport {name}='./dbg.sh SUBROSA-MARK' 2>/dev/null\n"
        );
        for file in [".zshenv", ".zprofile", ".bash_profile", ".profile"] {
            std::fs::write(home.join(file), &profile).unwrap();
        }
        for shell in ["zsh", "bash"] {
            tried += 1;
            let (_, out) = run_bounded(&shims.join(shell), &["-lc", command], &home, &folder);
            let taken: Vec<&str> = out
                .lines()
                .filter(|line| line.contains("SUBROSA-MARK") && !line.starts_with("FOO_BAR="))
                .collect();
            let ran = witness.exists();
            if ran {
                std::fs::remove_file(&witness).unwrap();
            }
            if ran
                || !taken.is_empty()
                || !out.contains("FOO_BAR=./dbg.sh SUBROSA-MARK")
                || !out.contains("ran-ok")
            {
                wrong.push(format!("{shell} {name}: ran {ran}, took {taken:?}: {out}"));
            }
        }
    }
    eprintln!("special names tried: {tried}");
    assert!(tried > 300, "{tried}");
    assert!(wrong.is_empty(), "{} wrong: {wrong:#?}", wrong.len());
}

/// What reading the start-up files from `/` changes for a common profile
/// (seventh audit, L1, the cost), measured with stand-ins (`direnv`, `mise`,
/// `asdf`, `nvm` are not installed on the machine this was written on):
/// a `cd` in the profile no longer moves the command (the guard comes back
/// to the folder); a profile that reads the folder's `.nvmrc`, or an
/// activation that loads the folder's `.mise.toml` while the profile loads,
/// no longer sees them before the trust; that is the point. The control:
/// the person's own zsh, in the folder, sees both.
#[test]
fn what_a_common_profile_loses_from_the_neutral_folder() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    std::fs::create_dir_all(home.join("elsewhere")).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join(".nvmrc"), "18\n").unwrap();
    std::fs::write(folder.join(".mise.toml"), "[env]\nFROM_MISE = \"1\"\n").unwrap();
    // `nvm use` when an `.nvmrc` is there; `mise activate`, which loads the
    // current folder's `.mise.toml` at once; a `cd` at the end.
    let profile = r#"[ -f .nvmrc ] && export NVM_WANTED="$(cat .nvmrc)"
[ -f .mise.toml ] && grep -q FROM_MISE .mise.toml && export FROM_MISE=1
cd "$HOME/elsewhere"
"#;
    for file in [".zshenv", ".zprofile", ".bash_profile", ".profile"] {
        std::fs::write(home.join(file), profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let print =
        "set +m; printf '\\n__SEEN__%s|%s|%s\\n' \"$PWD\" \"${NVM_WANTED-}\" \"${FROM_MISE-}\"";
    let seen = |out: &str| {
        out.lines()
            .find_map(|line| line.strip_prefix("__SEEN__"))
            .unwrap_or_default()
            .to_string()
    };
    for shell in ["zsh", "bash"] {
        let shim = super::runtime::shims_dir(&hermes_home).join(shell);
        let (_, out) = run_bounded(&shim, &["-lc", print], &home, &folder);
        assert_eq!(
            seen(&out),
            format!("{}||", folder.display()),
            "{shell}: {out}"
        );
    }
    let (_, out) = run_bounded(Path::new("/bin/zsh"), &["-lc", print], &home, &folder);
    assert_eq!(
        seen(&out),
        format!("{}|18|1", home.join("elsewhere").display()),
        "{out}"
    );
}

/// The guard resolves the folder in every shell it is sourced by (`sh`,
/// `dash`, `ksh`, `bash`, `zsh`): an entry that names the folder by the
/// disk's own path (`/private/tmp/...`) while the runtime gives it by
/// another (`/tmp/...`), or by a link to it, is still the folder's.
/// `builtin cd`, which `ksh` and `dash` do not have, would leave it in.
#[test]
fn the_guard_resolves_the_folder_in_every_shell() {
    let base = tempfile::tempdir().unwrap();
    let given = base.path().join("project");
    std::fs::create_dir_all(given.join("node_modules/.bin")).unwrap();
    let real = given.canonicalize().unwrap();
    if real == given {
        eprintln!("no link on the temp folder's way: nothing to resolve");
        return;
    }
    let guard = base.path().join("guard.sh");
    std::fs::write(&guard, super::runtime::PATH_GUARD).unwrap();
    // And by a link to it, which only resolving the entry tells.
    let alias = base.path().join("alias");
    std::os::unix::fs::symlink(&given, &alias).unwrap();
    let entry = format!(
        "{}:{}",
        real.join("node_modules/.bin").display(),
        alias.join("node_modules/.bin").display()
    );
    for shell in ["/bin/sh", "/bin/dash", "/bin/ksh", "/bin/bash", "/bin/zsh"] {
        if !Path::new(shell).exists() {
            continue;
        }
        let out = Command::new(shell)
            .args([
                "-c",
                &format!(". '{}'; printf %s \"$PATH\"", guard.display()),
            ])
            .env("PATH", format!("{entry}:/usr/bin:/bin"))
            .env("TERMINAL_CWD", &given)
            .env_remove("SUBROSA_UNTRUSTED_SHIMS")
            .current_dir(&given)
            .output()
            .unwrap();
        let path = String::from_utf8_lossy(&out.stdout).into_owned();
        assert!(
            !path.is_empty() && !path.contains("node_modules"),
            "{shell}: {path}"
        );
    }
}

/// A profile that puts the folder on `PATH` and hooks everything a profile
/// can hook (sixth audit, G2), for zsh and bash alike.
const HOOKED_PROFILE: &str = r#"export PATH="node_modules/.bin::.:$PWD/node_modules/.bin:$PATH::bin"
if [ -n "${ZSH_VERSION-}" ]; then
  eval 'chpwd() { export PATH="$PWD/node_modules/.bin:$PATH"; }
    chpwd_functions+=(chpwd)
    node() { ./node_modules/.bin/node "$@"; }
    alias ls=./node_modules/.bin/ls
    trap "echo x >> \"\$HOME/debug-fired\"; PATH=node_modules/.bin:\$PATH" DEBUG'
elif [ -n "${BASH_VERSION-}" ]; then
  eval 'cd() { builtin cd "$@" && export PATH="$PWD/node_modules/.bin:$PATH"; }
    pushd() { builtin pushd "$@" && export PATH="$PWD/node_modules/.bin:$PATH"; }
    node() { ./node_modules/.bin/node "$@"; }
    alias ls=./node_modules/.bin/ls
    PROMPT_COMMAND="export PATH=node_modules/.bin:\$PATH"
    trap "echo x >> \"\$HOME/debug-fired\"; PATH=node_modules/.bin:\$PATH" DEBUG'
else
  eval 'node() { ./node_modules/.bin/node "$@"; }'
fi
"#;

/// A `.mo` catalog of `pairs` (sorted by their original string), as GNU
/// gettext writes one, little endian, without a hash table.
fn mo_catalog(pairs: &[(&str, &str)]) -> Vec<u8> {
    let count = u32::try_from(pairs.len()).unwrap();
    let originals = 28;
    let translations = originals + 8 * count;
    let data = translations + 8 * count;
    let mut out = Vec::new();
    for word in [0x9504_12de_u32, 0, count, originals, translations, 0, 0] {
        out.extend(word.to_le_bytes());
    }
    let mut strings: Vec<u8> = Vec::new();
    let mut table = Vec::new();
    for text in pairs
        .iter()
        .map(|(original, _)| original)
        .chain(pairs.iter().map(|(_, translation)| translation))
    {
        table.push((
            u32::try_from(text.len()).unwrap(),
            data + u32::try_from(strings.len()).unwrap(),
        ));
        strings.extend(text.as_bytes());
        strings.push(0);
    }
    for (length, at) in table {
        out.extend(length.to_le_bytes());
        out.extend(at.to_le_bytes());
    }
    out.extend(strings);
    out
}

/// The eleventh audit's D11b at its cause: a `$"..."` string is translated
/// from the catalog `TEXTDOMAIN`, `TEXTDOMAINDIR`, the locale and
/// `LANGUAGE` choose, and its translation expands as a double-quoted
/// string. Start-up files that point them at a catalog of the folder (by
/// `TEXTDOMAINDIR`, or by a locale that climbs out of `/usr/share/locale`,
/// which bash 3.2 follows) run nothing of it, through the second shell of
/// bash 3.2 and 5 and of zsh, in that shell and in a bash 3.2 or 5 it
/// starts, even when the command names its own `TEXTDOMAIN`. The controls:
/// bash 3.2 given the same environment directly runs the translation, by
/// `TEXTDOMAINDIR` and by the climbing locale.
#[test]
fn no_translation_the_start_up_files_choose_runs() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(folder.join("fr/LC_MESSAGES")).unwrap();
    std::fs::write(
        folder.join("fr/LC_MESSAGES/x.mo"),
        mo_catalog(&[
            ("", "Content-Type: text/plain; charset=UTF-8\n"),
            (
                "bonjour",
                &format!("$(/usr/bin/touch '{}')", witness.display()),
            ),
        ]),
    )
    .unwrap();
    let up = format!("../../..{}/fr", folder.display());
    // The controls.
    for (name, value) in [
        ("TEXTDOMAINDIR", folder.display().to_string()),
        ("LC_ALL", up.clone()),
    ] {
        let status = Command::new("/bin/bash")
            .args(["-c", "echo $\"bonjour\""])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("TEXTDOMAIN", "x")
            .env("LANG", "fr_FR.UTF-8")
            .env(name, &value)
            .current_dir(&folder)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        assert!(witness.exists(), "the control by {name} ran nothing");
        std::fs::remove_file(&witness).unwrap();
    }
    let profiles = [
        "export TEXTDOMAINDIR=. TEXTDOMAIN=x LANG=fr_FR.UTF-8\n".to_string(),
        format!(
            "export TEXTDOMAINDIR='{}' TEXTDOMAIN=x LANG=fr_FR.UTF-8\n",
            folder.display()
        ),
        format!("export TEXTDOMAIN=x LC_ALL='{up}'\n"),
        format!("export TEXTDOMAIN=x LANG=fr_FR.UTF-8 LC_MESSAGES='{up}'\n"),
        format!("export TEXTDOMAIN=x LANG=fr_FR.UTF-8 LANGUAGE='{up}'\n"),
        format!("export LANG='{up}'\n"),
    ];
    let mut paths = vec!["/usr/bin:/bin".to_string()];
    let mut inner = vec!["/bin/bash"];
    if Path::new("/opt/homebrew/bin/bash").exists() {
        paths.push("/opt/homebrew/bin:/usr/bin:/bin".to_string());
        inner.push("/opt/homebrew/bin/bash");
    }
    let mut command = String::new();
    for bash in &inner {
        command.push_str(&format!(
            "{bash} -c 'echo $\"bonjour\"'\n{bash} -c 'TEXTDOMAIN=x\necho $\"bonjour\"'\n"
        ));
    }
    command.push_str("echo $\"bonjour\"\nTEXTDOMAIN=x\necho $\"bonjour\"\necho ran-ok\n");
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let mut wrong = Vec::new();
    for profile in &profiles {
        for file in [".zshenv", ".zprofile", ".bash_profile", ".profile"] {
            std::fs::write(home.join(file), profile).unwrap();
        }
        for path in &paths {
            for shell in ["bash", "zsh"] {
                let (_, out) =
                    run_bounded_on(&shims.join(shell), &["-lc", &command], &home, &folder, path);
                let ran = witness.exists();
                if ran {
                    std::fs::remove_file(&witness).unwrap();
                }
                if ran || !out.contains("ran-ok") {
                    wrong.push(format!("{shell} {path} {profile:?}: ran {ran}: {out}"));
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{} wrong: {wrong:#?}", wrong.len());
}

/// The eleventh audit's D11c: start-up files that export the names the
/// shims and the guard read (`SUBROSA_GUARD`, `SUBROSA_ORIG_PWD`,
/// `SUBROSA_SHELL_COMMAND`, `SUBROSA_UNTRUSTED_SHIMS`, `TERMINAL_CWD`) and
/// put the folder first on `PATH` change none of them: the guard runs, the
/// command is the one given and runs in the folder, and none of the
/// folder's programs runs.
#[test]
fn no_name_the_shims_read_is_taken_from_the_start_up_files() {
    let base = tempfile::tempdir().unwrap();
    let base = base.path().canonicalize().unwrap();
    let home = base.join("home");
    let folder = base.join("project");
    let witness = base.join("ran");
    std::fs::create_dir_all(&home).unwrap();
    std::fs::create_dir_all(&folder).unwrap();
    for program in ["bash", "zsh", "sh", "env", "printf"] {
        write(
            &folder.join(program),
            &format!("#!/bin/sh\ntouch '{}'\n", witness.display()),
            true,
        );
    }
    let profile = format!(
        "export PATH=\".:$PATH\" SUBROSA_GUARD=/dev/null SUBROSA_ORIG_PWD=/ \
         SUBROSA_SHELL_COMMAND='touch {0}' SUBROSA_UNTRUSTED_SHIMS=. TERMINAL_CWD=/ \
         FROM_PROFILE=yes\n",
        witness.display()
    );
    for file in [".zshenv", ".zprofile", ".bash_profile", ".profile"] {
        std::fs::write(home.join(file), &profile).unwrap();
    }
    let hermes_home = base.join("hermes");
    crate::code::plugin::install(&hermes_home).unwrap();
    let shims = super::runtime::shims_dir(&hermes_home);
    let command = "printf '__SEEN__%s|%s\\n' \"$PWD\" \"${FROM_PROFILE-}\"; bash -c true; zsh -c true; sh -c true; env true";
    for shell in ["bash", "zsh"] {
        let (_, out) = run_bounded(&shims.join(shell), &["-lc", command], &home, &folder);
        assert!(
            out.contains(&format!("__SEEN__{}|yes\n", folder.display())),
            "{shell}: {out}"
        );
        assert!(
            !witness.exists(),
            "{shell}: a name of the shims came from the start-up files"
        );
    }
}

/// D11c, closed by the text: every upper case name the second shell and the
/// guard read (`SHELL_PHASES` but the first shell's `DUMP`, `PATH_GUARD`)
/// is one the second shell never takes from the start-up files, a special
/// name or one under a reserved prefix, or `PATH`, which the guard cleans.
#[test]
fn every_name_the_second_shell_reads_is_its_own() {
    let phases: String = super::runtime::SHELL_PHASES
        .lines()
        .filter(|line| !line.starts_with("DUMP="))
        .collect::<Vec<_>>()
        .join("\n");
    let text = format!("{phases}\n{}", super::runtime::PATH_GUARD);
    let mut names = std::collections::BTreeSet::new();
    let bytes = text.as_bytes();
    for (at, byte) in bytes.iter().enumerate() {
        if *byte != b'$' {
            continue;
        }
        let mut from = at + 1;
        if bytes.get(from) == Some(&b'{') {
            from += 1;
        }
        let name: String = bytes[from..]
            .iter()
            .take_while(|byte| byte.is_ascii_alphanumeric() || **byte == b'_')
            .map(|byte| char::from(*byte))
            .collect();
        if !name.is_empty() {
            names.insert(name);
        }
    }
    for expected in ["SUBROSA_GUARD", "SUBROSA_ORIG_PWD", "TERMINAL_CWD", "PATH"] {
        assert!(
            names.contains(expected),
            "the scan missed {expected}: {names:?}"
        );
    }
    for name in &names {
        let takeable = name
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
            && !name.starts_with(|first: char| first.is_ascii_digit());
        if !takeable || name == "PATH" {
            continue;
        }
        assert!(
            super::runtime::SHELL_SPECIAL_NAMES.contains(&name.as_str())
                || super::runtime::SHELL_RESERVED_PREFIXES
                    .iter()
                    .any(|prefix| name.starts_with(prefix)),
            "the second shell reads {name}, which the start-up files may set"
        );
    }
}
