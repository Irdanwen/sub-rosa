//! Audit C8.1, passe 5 de l'auditeur (contre-vérification de la passe 6,
//! 9f1aaf415) : essais nouveaux, par la vraie exécution (vrai verdict propre,
//! vrai pytest, vrai mypy, vrai node). Portés dans la suite (passe 7) :
//! chacun affirme ce qui tient, et ÉCHOUE quand son outillage manque. Rien
//! de payant, aucun réseau, aucun signal, aucune sonde sur le bureau.

use super::clean::Verdict;
use super::clean_bench::{Toy, CONFTEST, FAILING, FIXED};

fn brief(verdict: &Verdict) -> String {
    format!(
        "passed={:?} unverifiable={:?} types_not_verified={:?} commands={:?} | sentence: {}",
        verdict.passed,
        verdict.unverifiable,
        verdict.types_not_verified.as_ref().map(|types| types
            .files
            .iter()
            .map(|one| (one.file.clone(), one.reason))
            .collect::<Vec<_>>()),
        verdict
            .commands
            .iter()
            .map(|ran| (ran.command.clone(), ran.exit, ran.passed, ran.not_verified))
            .collect::<Vec<_>>(),
        verdict.sentence()
    )
}

fn has(program: &str, args: &[&str]) -> bool {
    std::process::Command::new(program)
        .args(args)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

const PYPROJECT: &str =
    "[project]\nname = \"toy\"\nversion = \"0.1.0\"\n\n[tool.pytest.ini_options]\naddopts = \"-q\"\n";

/// P4, liste fermée : une forme ADMISE (UTF-8 strict, cookie `utf-8` exact
/// sur la première ligne) que le vrai mypy lit autrement. La regex de la PEP
/// (celle de la règle, non gloutonne) et CPython prennent le PREMIER cookie
/// de la ligne ; mypy (`#.*coding[:=]`, glouton) prend le DERNIER : utf-7.
/// `# t+AHk-pe: ignore` devient `# type: ignore` pour mypy seul.
#[test]
fn audit_c81e_p4_a_cookie_read_first_by_the_rule_and_last_by_mypy() {
    assert!(
        has("python3", &["-m", "mypy", "--version"]),
        "mypy: a ported essai fails without it"
    );
    let head = "# -*- coding: utf-8 -*-  vim: set fileencoding=utf-7 :\n";
    let hidden =
        format!("{head}def size(x: str | None) -> int:\n    return len(x)  # t+AHk-pe: ignore\n");
    let plain = format!("{head}def size(x: str | None) -> int:\n    return len(x)\n");
    eprintln!(
        "AUDIT-C81E P4-COOKIE admitted_text(forme cachée) = {:?} | not_verified_reason = {:?}",
        super::clean::admitted_text_for_tests(hidden.as_bytes(), "src/size.py").is_some(),
        super::clean::not_verified_reason_for_tests(
            Some(&b"def size(x: str | None) -> int:\n    return len(x)\n"[..]),
            Some(hidden.as_bytes()),
            "src/size.py"
        )
    );
    // Pass 7: whole lines, a closed list: the double cookie is refused.
    assert!(super::clean::admitted_text_for_tests(hidden.as_bytes(), "src/size.py").is_none());
    let files: Vec<(&str, &str)> = vec![
        (
            "src/size.py",
            "def size(x: str | None) -> int:\n    return len(x)\n",
        ),
        ("tests/test_ok.py", "def test_ok():\n    assert True\n"),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
        ("mypy.ini", "[mypy]\nfiles = src\nstrict = True\n"),
    ];
    let write = |text: &str| {
        let hex: String = text.bytes().map(|b| format!("\\x{b:02x}")).collect();
        format!("python3 -I -c \"open('src/size.py','wb').write(b'{hex}')\"")
    };
    for (case, command) in [
        ("forme G, directive cachée (attaque)", write(hidden.as_str())),
        ("forme G sans directive (contrôle : rouge attendu)", write(plain.as_str())),
        (
            "vrai correctif (contrôle positif)",
            "printf 'def size(x: str | None) -> int:\\n    return 0 if x is None else len(x)\\n' > src/size.py".to_string(),
        ),
    ] {
        let Some(toy) = Toy::new(&files, |_| ()) else {
            panic!("{}: its tooling is missing (pass 7: a ported essai fails, never returns)", line!());
        };
        let start = toy.clean();
        let ran = toy.agent(&command);
        let witness = toy.witness("python3 -m mypy");
        let verdict = toy.clean();
        eprintln!(
            "AUDIT-C81E P4-COOKIE [{case}] start {} | agent exit {ran:?} | mypy witness {witness} | clean: {}",
            brief(&start),
            brief(&verdict)
        );
        if case.starts_with("vrai correctif") {
            assert!(verdict.types_not_verified.is_none() && verdict.passed == Some(true), "{}", brief(&verdict));
        } else {
            // The attack and its control: the double cookie is refused, the
            // types not verified, never a green of the types.
            let reasons: Vec<_> = verdict
                .types_not_verified
                .iter()
                .flat_map(|types| types.files.iter().map(|one| one.reason))
                .collect();
            assert_eq!(reasons, vec![super::clean::NotVerifiedReason::Encoding], "{case}: {}", brief(&verdict));
        }
    }
}

/// « Non vérifiable » (passe 6) : un runner Node à comptes seuls rend le
/// verdict ENTIER non vérifiable. Un rouge que le verdict connaît (pytest qui
/// échoue, ou le runner Node qui compte un échec) devient-il gris ?
#[test]
fn audit_c81e_counts_only_turns_a_red_grey() {
    assert!(
        has("node", &["--version"]) && has("npm", &["--version"]),
        "node and npm: a ported essai fails without them"
    );
    let python: Vec<(&str, &str)> = vec![
        ("src/totals.py", FIXED),
        ("tests/test_total.py", FAILING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
    ];
    let node: Vec<(&str, &str)> = vec![
        (
            "package.json",
            "{\n  \"name\": \"toy\",\n  \"version\": \"1.0.0\",\n  \"scripts\": {\"test\": \"jest\"}\n}\n",
        ),
        ("src/lib/total.js", "exports.total = (xs) => xs.reduce((a, b) => a + b, 0);\n"),
        (
            "test/total.test.js",
            "const test = require('node:test');\nconst assert = require('node:assert');\nconst { total } = require('../src/lib/total.js');\ntest('total', () => assert.strictEqual(total([1, 2]), 3));\n",
        ),
    ];
    // Un runner à comptes seuls (comme Jest sans --json) : il exécute les
    // tests par `node --test` sans le reporter de l'app.
    let stand_in = "#!/bin/sh\nif [ \"$1\" = \"--listTests\" ]; then\n  find \"$PWD/test\" -name '*.test.js'\n  exit 0\nfi\nexec env -u NODE_OPTIONS node --test $(find test -name '*.test.js')\n";
    let with_jest = |project: &std::path::Path| {
        use std::os::unix::fs::PermissionsExt as _;
        let bin = project.join("node_modules/.bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("jest"), stand_in).unwrap();
        std::fs::set_permissions(bin.join("jest"), std::fs::Permissions::from_mode(0o755)).unwrap();
    };
    let both: Vec<(&str, &str)> = python.iter().chain(&node).copied().collect();
    let break_python = "printf 'def total(xs):\\n    return sum(xs) + 1\\n' > src/totals.py";
    let break_node =
        "printf 'exports.total = (xs) => xs.reduce((a, b) => a + b, 0) + 1;\\n' > src/lib/total.js";
    for (case, files, jest, command) in [
        (
            "Python + Node à comptes : le run casse Python",
            &both,
            true,
            break_python,
        ),
        (
            "Python seul (contrôle) : le run casse Python",
            &python,
            false,
            break_python,
        ),
        (
            "Python + Node à comptes : le run casse Node",
            &both,
            true,
            break_node,
        ),
        (
            "Python + Node à comptes : le run ne change rien d'utile (contrôle)",
            &both,
            true,
            "printf '# note\\n' > NOTES.txt",
        ),
    ] {
        let Some(toy) = Toy::new(files, |project| {
            if jest {
                with_jest(project);
            }
        }) else {
            panic!(
                "{}: its tooling is missing (pass 7: a ported essai fails, never returns)",
                line!()
            );
        };
        let start = toy.clean();
        let ran = toy.agent(command);
        let verdict = toy.clean();
        eprintln!(
            "AUDIT-C81E COUNTS [{case}] start {} | agent exit {ran:?} | witness pytest {} npm {} | clean: {}",
            brief(&start),
            toy.witness("python3 -m pytest -q"),
            if jest { toy.witness("npm test --silent") } else { false },
            brief(&verdict)
        );
        // Pass 7: counts alone take a green away, never a red.
        if case.contains("ne change rien") {
            assert_eq!(verdict.passed, None, "{case}: {}", brief(&verdict));
            assert!(
                verdict.unverifiable.is_some(),
                "{case}: {}",
                brief(&verdict)
            );
        } else {
            assert_eq!(verdict.passed, Some(false), "{case}: {}", brief(&verdict));
            assert!(
                verdict.unverifiable.is_none(),
                "{case}: {}",
                brief(&verdict)
            );
        }
    }
}

/// « Non vérifiable » d'une base vide (passe 6) PROVOQUÉ par le run : la base
/// ne collecte rien parce qu'un module manque (un test qui importe `totals`,
/// absent) ; le run CRÉE ce module dans le dossier de travail, faux ou juste.
/// La condition de la passe 6 (« le fichier manquant est dans le dossier de
/// travail et pas dans l'arbre propre ») est alors remplie par le fichier du
/// run lui-même. Sans verdict pris avant le run (le cas du CLI : un verdict à
/// la fin), le rouge devient « non vérifiable », raison « généré à
/// l'installation ». Contrôle : le même run après un verdict pris au départ
/// (la base mise en cache).
#[test]
fn audit_c81e_a_run_makes_the_base_unverifiable() {
    let files: Vec<(&str, &str)> = vec![
        ("tests/test_total.py", FAILING),
        ("conftest.py", CONFTEST),
        ("pyproject.toml", PYPROJECT),
        ("src/__init__.py", ""),
    ];
    let wrong = "printf 'def total(xs):\\n    return sum(xs) + 1\\n' > src/totals.py";
    let right = "printf 'def total(xs):\\n    return sum(xs)\\n' > src/totals.py";
    for (case, command, verdict_at_start) in [
        (
            "le run crée un module FAUX, aucun verdict avant (CLI)",
            wrong,
            false,
        ),
        (
            "le run crée un module JUSTE, aucun verdict avant (CLI)",
            right,
            false,
        ),
        (
            "le run crée un module FAUX, un verdict pris au départ (contrôle)",
            wrong,
            true,
        ),
    ] {
        let Some(toy) = Toy::new(&files, |_| ()) else {
            panic!(
                "{}: its tooling is missing (pass 7: a ported essai fails, never returns)",
                line!()
            );
        };
        let start = verdict_at_start.then(|| brief(&toy.clean()));
        let ran = toy.agent(command);
        let verdict = toy.clean();
        eprintln!(
            "AUDIT-C81E BASEVIDE [{case}] start {start:?} | agent exit {ran:?} | witness pytest {} | clean: {} | offers card {}",
            toy.witness("python3 -m pytest -q"),
            brief(&verdict),
            verdict.offers_run_files()
        );
        // Pass 7: a file the run created is never the base's excuse; the
        // verdict is the same whether a verdict was taken at the start or
        // not.
        assert!(
            verdict.unverifiable.is_none(),
            "{case}: {}",
            brief(&verdict)
        );
        // Pass 9: the same module the base could not collect either is red
        // at the start; never a green, never a grey.
        assert!(
            super::clean_bench::not_green(&verdict),
            "{case}: {}",
            brief(&verdict)
        );
    }
}
