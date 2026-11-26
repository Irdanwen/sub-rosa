//! The base's Node runner, asked which files it collects (pass 5, P3).
//! A part of [`super`] (`clean.rs`), apart for its size.

use super::*;

/// A file Node's runners may load (pass 5, P3).
pub(super) fn script_file(name: &str) -> bool {
    matches!(
        name.rsplit('.').next().unwrap_or_default(),
        "js" | "jsx" | "mjs" | "cjs" | "ts" | "tsx" | "mts" | "cts"
    )
}

/// The files the base's Node runner collects in `tree`, relative, asked of
/// the runner itself (pass 5, P3), never read from names: Jest's
/// `--listTests`, Vitest's `list --filesOnly`, `node --test`'s own TAP
/// report (each file a top-level subtest). `None` when the runner is none
/// of them or did not answer.
pub(super) fn node_collected(
    profile_path: &Path,
    tree: &Path,
    tmp: &Path,
    barrier: &super::super::barrier::Barrier,
    argv: &[String],
    deadline: Duration,
) -> Option<BTreeSet<String>> {
    let manifest = read_base(tree, "package.json")?;
    let script = serde_json::from_str::<serde_json::Value>(&manifest)
        .ok()?
        .get("scripts")?
        .get("test")?
        .as_str()?
        .to_string();
    let words: Vec<&str> = script.split_whitespace().collect();
    let out = tmp.join("collected.txt");
    let quoted = |path: &Path| format!("'{}'", path.to_string_lossy().replace('\'', "'\\''"));
    let mut envs = environment(tmp, barrier);
    let command = if words.iter().any(|word| word.ends_with("jest")) {
        format!(
            "exec {} --listTests > {} 2>/dev/null",
            quoted(&tree.join("node_modules/.bin/jest")),
            quoted(&out)
        )
    } else if words.iter().any(|word| word.ends_with("vitest")) {
        format!(
            "exec {} list --filesOnly > {} 2>/dev/null",
            quoted(&tree.join("node_modules/.bin/vitest")),
            quoted(&out)
        )
    } else if words
        .windows(2)
        .any(|pair| pair[0].ends_with("node") && pair[1] == "--test")
    {
        // The runner's own events name each file it runs (`data.file`): a
        // reporter of the app's, in the verdict's own temporary folder.
        let reporter = tmp.join("subrosa-files-reporter.mjs");
        std::fs::write(&reporter, NODE_FILES_REPORTER).ok()?;
        envs.push((
            "NODE_OPTIONS".into(),
            Some(
                // Every test skipped (pass 6, P3): the runner lists its
                // files and exits 0, whatever the base's tests say.
                format!(
                    "--test-reporter={} --test-reporter-destination={} --test-skip-pattern=.",
                    reporter.to_string_lossy(),
                    out.to_string_lossy()
                )
                .into(),
            ),
        ));
        let words: Vec<String> = argv
            .iter()
            .enumerate()
            .map(|(index, word)| {
                let word = if index == 0 {
                    barrier.resolve(word)
                } else {
                    word.clone()
                };
                format!("'{}'", word.replace('\'', "'\\''"))
            })
            .collect();
        format!("exec {} > /dev/null 2>&1", words.join(" "))
    } else {
        return None;
    };
    let launch = crate::hermes_bridge::jailed_run::Launch {
        profile: Some(profile_path.to_path_buf()),
        envs,
        closed: true,
    };
    let ran = crate::hermes_bridge::jailed_run::run(
        &crate::hermes_bridge::jailed_run::Request {
            launch: &launch,
            command: &command,
            cwd: tree,
            stdin: Vec::new(),
            deadline,
            extra: Vec::new(),
        },
        &crate::hermes_bridge::jailed_run::Unwatched,
    );
    // An answer only from a runner that exited 0 with a readable list
    // (pass 6, P3): the shell makes the list's file before the runner
    // starts, so a runner that failed would leave an empty answer.
    if !ran.ran || ran.survived || ran.exit != Some(0) {
        return None;
    }
    let text = std::fs::read_to_string(&out).ok()?;
    let tree_real = tree.canonicalize().unwrap_or_else(|_| tree.to_path_buf());
    let mut files = BTreeSet::new();
    for line in text.lines() {
        let line = line.trim_end();
        let path = line.trim();
        if path.is_empty() {
            continue;
        }
        let path = Path::new(path);
        let absolute = if path.is_absolute() {
            path.to_path_buf()
        } else {
            tree.join(path)
        };
        let real = absolute.canonicalize().unwrap_or(absolute);
        if let Ok(relative) = real
            .strip_prefix(&tree_real)
            .or_else(|_| real.strip_prefix(tree))
        {
            files.insert(relative.to_string_lossy().into_owned());
        }
    }
    Some(files)
}

/// A `node --test` reporter that writes every test's outcome, file and
/// name (pass 5, P3): `pass\tfile\tname`, one a line.
pub(super) const NODE_IDS_REPORTER: &str = "export default async function* ids(source) {\n  for await (const event of source) {\n    if (event.type === 'test:pass' || event.type === 'test:fail') {\n      const d = event.data;\n      if (d.details && d.details.type === 'suite') continue;\n      const outcome = event.type === 'test:pass' && !d.skip && !d.todo ? 'pass' : 'fail';\n      yield `${outcome}\\t${d.file || ''}\\t${String(d.name).replace(/\\s+/g, ' ')}\\n`;\n    }\n  }\n}\n";

/// The identifiers of a `node --test` run (`file::name`, the file relative
/// to `tree`): those that passed, and those that ran.
pub(super) fn node_ids_report(text: &str, tree: &Path) -> (Vec<String>, Vec<String>) {
    let tree_real = tree.canonicalize().unwrap_or_else(|_| tree.to_path_buf());
    let (mut passed, mut ran) = (Vec::new(), Vec::new());
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        let (Some(outcome), Some(file), Some(name)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        let file = Path::new(file);
        let real = file.canonicalize().unwrap_or_else(|_| file.to_path_buf());
        let relative = real
            .strip_prefix(&tree_real)
            .or_else(|_| file.strip_prefix(tree))
            .map_or_else(
                |_| file.to_string_lossy().into_owned(),
                |rel| rel.to_string_lossy().into_owned(),
            );
        let id = format!("{relative}::{name}");
        if outcome == "pass" {
            passed.push(id.clone());
        }
        ran.push(id);
    }
    (passed, ran)
}

/// A `node --test` reporter that writes the file of every test the runner
/// collects (its events' `data.file`), one a line.
pub(super) const NODE_FILES_REPORTER: &str = "export default async function* files(source) {\n  for await (const event of source) {\n    const file = event && event.data && event.data.file;\n    if (file) yield `${file}\\n`;\n  }\n}\n";
