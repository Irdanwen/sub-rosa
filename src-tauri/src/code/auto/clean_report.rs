//! The runners' reports read by identifier, and what the base's tests say (passes 3 to 8).
//! A part of [`super`] (`clean.rs`), apart for its size.

use super::*;

/// Every test the base ran must run again and pass, by identifier (a test
/// gone, skipped, ignored or `xfail` is a failure), and at least as many
/// tests must pass, never none (security review of pass 3: tests live in
/// source files too). Node, whose runners name no identifier here: none
/// failed, and at least as many passed as the base ran. Returns the
/// identifiers not passed (empty when it holds), or `None` when it cannot
/// be told.
/// The identifiers of `ids`, each with how many times (pass 8).
pub(super) fn tally(ids: &[String]) -> std::collections::BTreeMap<&str, usize> {
    let mut out = std::collections::BTreeMap::new();
    for id in ids {
        *out.entry(id.as_str()).or_default() += 1;
    }
    out
}
pub(super) fn take(map: &mut std::collections::BTreeMap<&str, usize>, id: &str) -> bool {
    match map.get_mut(id) {
        Some(count) if *count > 0 => {
            *count -= 1;
            true
        }
        _ => false,
    }
}

pub(super) fn base_tests_missing(
    ecosystem: &Ecosystem,
    base: &Report,
    now: &Report,
) -> Option<(Vec<String>, Vec<String>)> {
    if *ecosystem == Ecosystem::Types {
        // A type checker lists no tests: its exit says it all, but for its
        // errors already there at the start (pass 9): each error of now is
        // one of the base's (file, code, message, as many times), or red.
        let mut at_base = tally(&base.type_errors);
        let (mut missing, mut red) = (Vec::new(), Vec::new());
        for error in &now.type_errors {
            if take(&mut at_base, error) {
                red.push(error.clone());
            } else {
                missing.push(format!("{error} (a new type error)"));
            }
        }
        return Some((missing, red));
    }
    // Node with identifiers (`node --test`, pass 5): every test of the base
    // by identifier, as pytest's; and no failure counted either.
    if *ecosystem == Ecosystem::Node && !base.ran.is_empty() {
        if now.counts.is_some_and(|(_, failed)| failed > 0) && base.ran.len() == base.passed.len() {
            return Some((vec!["a test failed".into()], Vec::new()));
        }
    } else if *ecosystem == Ecosystem::Node {
        let (passed, failed) = now.counts?;
        let (base_passed, base_failed) = base.counts?;
        let wanted = base_passed + base_failed;
        return Some((
            if failed == 0 && passed >= wanted && passed > 0 {
                Vec::new()
            } else {
                vec![format!(
                    "{passed} passed, {failed} failed, {wanted} at the base"
                )]
            },
            Vec::new(),
        ));
    }
    // Pass 8 (the pilot's decision): a test is the identifier the runner's
    // report gives, never a name the run chose. Green at the base: it must
    // pass now. Red at the base: passing now, or red still (`base_red`);
    // gone is a red. A test that fails now and the base did not run is red.
    let mut passes_now = tally(&now.passed);
    let mut green_at_base = tally(&base.passed);
    let mut failed_now = tally(&now.ran);
    for id in &now.passed {
        take(&mut failed_now, id);
    }
    let (mut missing, mut base_red) = (Vec::new(), Vec::new());
    for id in &base.ran {
        let green = take(&mut green_at_base, id);
        if take(&mut passes_now, id) {
            continue;
        }
        if green {
            missing.push(id.clone());
        } else if take(&mut failed_now, id) {
            base_red.push(id.clone());
        } else {
            missing.push(format!("{id} (red at the start, gone)"));
        }
    }
    // Pass 9: a module the runner could not collect is red at the start
    // when the base could not collect it either, and red when the base did.
    let mut not_collected = tally(&base.collect_errors);
    for module in &now.collect_errors {
        if take(&mut not_collected, module) {
            base_red.push(format!("{module} (not collected at the start)"));
        } else {
            missing.push(format!("{module} (no longer collected)"));
        }
    }
    for (id, count) in failed_now {
        for _ in 0..count {
            missing.push(format!("{id} (failed, not a test of the base)"));
        }
    }
    if (now.passed.is_empty() && base_red.is_empty()) || now.passed.len() < base.passed.len() {
        missing.push(format!(
            "{} tests passed, {} at the base",
            now.passed.len(),
            base.passed.len()
        ));
    }
    Some((missing, base_red))
}

/// pytest's JUnit report, `-o junit_family=xunit1` (each case's file).
pub(super) fn junit_report(xml: &str) -> Report {
    let mut report = Report::default();
    let attribute = |tag: &str, name: &str| -> String {
        let key = format!(" {name}=\"");
        tag.find(&key)
            .and_then(|at| tag[at + key.len()..].split('"').next())
            .unwrap_or_default()
            .to_string()
    };
    let mut rest = xml;
    while let Some(start) = rest.find("<testcase ") {
        rest = &rest[start..];
        let end = rest.find('>').unwrap_or(rest.len());
        let tag = &rest[..end];
        let closed = tag.ends_with('/');
        let body = if closed {
            ""
        } else {
            &rest[end..rest.find("</testcase>").unwrap_or(rest.len())]
        };
        let id = format!(
            "{}::{}::{}",
            attribute(tag, "file"),
            attribute(tag, "classname"),
            attribute(tag, "name")
        );
        // A module pytest could not collect is no test of its own (its
        // tests count where they were collected).
        let collect_error = body.contains("message=\"collection failure\"");
        if collect_error {
            // Pass 9: the module the runner names, its identity.
            report.collect_errors.push(attribute(tag, "file"));
        }
        let skipped = body.contains("<skipped") || collect_error;
        let failed = body.contains("<failure") || body.contains("<error");
        if !skipped {
            report.ran.push(id.clone());
            if !failed {
                report.passed.push(id);
            }
        }
        rest = &rest[end.min(rest.len())..];
        if rest.len() <= 1 {
            break;
        }
        rest = &rest[1..];
    }
    report
}

/// libtest's lines: `test NAME ... ok|FAILED|ignored` (a doc test's name
/// included).
pub(super) fn libtest_report(output: &str) -> Report {
    let mut report = Report::default();
    for line in output.lines() {
        let Some(rest) = line.strip_prefix("test ") else {
            continue;
        };
        let Some((name, outcome)) = rest.rsplit_once(" ... ") else {
            continue;
        };
        let outcome = outcome.trim();
        if outcome.starts_with("ignored") {
            continue;
        }
        report.ran.push(name.to_string());
        if outcome == "ok" {
            report.passed.push(name.to_string());
        }
    }
    report
}

/// Node's counts, as its runners print them (`node --test`: `ℹ pass N`,
/// `# pass N`; vitest: `Tests  N passed`; jest: `Tests: N passed`).
pub(super) fn node_counts(output: &str) -> Option<(u64, u64)> {
    let number = |line: &str, word: &str| -> Option<u64> {
        let at = line.find(word)?;
        line[at + word.len()..]
            .split_whitespace()
            .next()?
            .trim_matches(|c: char| !c.is_ascii_digit())
            .parse()
            .ok()
    };
    let (mut passed, mut failed) = (None, None);
    for line in output.lines() {
        let line = line.trim_start_matches(|c: char| !c.is_ascii_alphanumeric() && c != '#');
        if let Some(n) = number(line, "# pass").or_else(|| {
            line.strip_prefix("pass ")
                .and_then(|r| r.trim().parse().ok())
        }) {
            passed = Some(n);
        }
        if let Some(n) = number(line, "# fail").or_else(|| {
            line.strip_prefix("fail ")
                .and_then(|r| r.trim().parse().ok())
        }) {
            failed = Some(n);
        }
        if line.starts_with("Tests") {
            for part in line.split(['(', ',', '|']) {
                let words: Vec<&str> = part.split_whitespace().collect();
                for pair in words.windows(2) {
                    let digits = pair[0].trim_start_matches("Tests:").trim();
                    if let Ok(n) = digits.parse::<u64>() {
                        match pair[1] {
                            "passed" => passed = Some(n),
                            "failed" => failed = Some(n),
                            _ => {}
                        }
                    }
                }
            }
        }
    }
    Some((passed?, failed.unwrap_or(0)))
}

/// Whether a command ended as its runner ends when tests failed, and only
/// so (pass 8): pytest's 1, libtest's 101 with its "FAILED" line, Node's 1.
/// An interruption, a collection error, a timeout is never that.
pub(super) fn fails_as_tests_failed(ecosystem: &Ecosystem, one: &Ran) -> bool {
    !one.timed_out
        && match ecosystem {
            // Pass 9: pytest's 2 when it could not collect, its modules named.
            Ecosystem::Python => {
                one.exit == Some(1)
                    || (one.exit == Some(2) && !one.report.collect_errors.is_empty())
            }
            Ecosystem::Node => one.exit == Some(1),
            Ecosystem::Rust => one.exit == Some(101) && one.output.contains("test result: FAILED"),
            // Pass 9: a type checker's errors, read on its output.
            Ecosystem::Types => {
                matches!(one.exit, Some(1 | 2)) && !one.report.type_errors.is_empty()
            }
        }
}

/// The type checker's errors on its output (pass 9), each as its identity:
/// `file [code] message`, without its line. mypy's `file:line: error:
/// message  [code]`, tsc's `file(line,col): error TSn: message`, pyright's
/// `file:line:col - error: message (rule)`. Notes and summaries are none.
pub(super) fn type_errors_of(output: &str) -> Vec<String> {
    let mut out = Vec::new();
    // Pass 10: mypy's context (`--show-error-context`), the function or the
    // class an error lies in, by file: part of its identity.
    let mut context: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for line in output.lines() {
        let line = line.trim();
        if let Some((file, note)) = line.split_once(": note: ") {
            if note == "At top level:" {
                context.remove(file);
            } else if let Some(within) = note
                .strip_prefix("In ")
                .and_then(|rest| rest.strip_suffix(':'))
            {
                context.insert(file.to_string(), within.to_string());
            }
            continue;
        }
        // tsc
        if let Some((head, rest)) = line.split_once("): error ") {
            if let Some((file, _)) = head.rsplit_once('(') {
                let (code, message) = rest.split_once(": ").unwrap_or((rest, ""));
                out.push(format!("{file} [{code}] {message}"));
                continue;
            }
        }
        // pyright
        if let Some((head, rest)) = line.split_once(" - error: ") {
            let file = head.split(':').next().unwrap_or(head);
            let (message, code) = match rest.rsplit_once(" (") {
                Some((message, code)) if code.ends_with(')') => {
                    (message, code.trim_end_matches(')'))
                }
                _ => (rest, ""),
            };
            out.push(format!("{file} [{code}] {message}"));
            continue;
        }
        // mypy
        let mut parts = line.splitn(3, ':');
        let (Some(file), Some(number), Some(rest)) = (parts.next(), parts.next(), parts.next())
        else {
            continue;
        };
        if file.is_empty() || !number.chars().all(|c| c.is_ascii_digit()) || number.is_empty() {
            continue;
        }
        let rest = rest.trim_start();
        // `file:line:col: error:` when columns are shown.
        let rest = match rest.split_once(':') {
            Some((col, after)) if !col.is_empty() && col.chars().all(|c| c.is_ascii_digit()) => {
                after.trim_start()
            }
            _ => rest,
        };
        let Some(message) = rest.strip_prefix("error:") else {
            continue;
        };
        let message = message.trim();
        let (message, code) = match message.rsplit_once("  [") {
            Some((message, code)) if code.ends_with(']') => (message, code.trim_end_matches(']')),
            _ => (message, ""),
        };
        match context.get(file) {
            Some(within) => out.push(format!("{file} [{code}] ({within}) {message}")),
            None => out.push(format!("{file} [{code}] {message}")),
        }
    }
    out
}
