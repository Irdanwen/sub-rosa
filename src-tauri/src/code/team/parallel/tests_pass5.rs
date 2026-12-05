//! The fifth pass of C7.7 (audit of 2026-12-04, B7 and B12): no sentence cuts a list of names
//! without counting the others, and one other is said in the singular, in six languages.

use super::merge::Sent;
use super::named::listed;
use super::watch::Escape;
use crate::i18n::{with_locale, Locale};

fn names(count: usize) -> Vec<String> {
    (0..count).map(|n| format!("f{n:02}.rs")).collect()
}

const LOCALES: [Locale; 5] = [Locale::Fr, Locale::De, Locale::Es, Locale::It, Locale::PtBr];

fn sentences(list: &[String]) -> Vec<(&'static str, String)> {
    vec![
        ("dirty", Sent::Dirty(list.to_vec()).sentence()),
        ("conflict", Sent::Conflict(list.to_vec()).sentence()),
        ("driver", Sent::Driver(list.to_vec()).sentence()),
        ("changed", Sent::Changed(list.to_vec()).sentence()),
        ("rules", Sent::RulesChanged(list.to_vec()).sentence()),
        (
            "escape",
            Escape {
                place: "main".into(),
                names: list.to_vec(),
            }
            .sentence(),
        ),
    ]
}

#[test]
fn a_merge_sentence_cut_at_twenty_says_how_many_others_there_are() {
    for (name, text) in sentences(&names(25))
        .into_iter()
        .filter(|(name, _)| *name != "escape")
    {
        assert!(
            text.contains("f19.rs") && !text.contains("f20.rs"),
            "{name}: {text}"
        );
        assert!(text.contains("and 5 more"), "{name}: {text}");
    }
    // Twenty are all named, with no count; the twenty-first is counted, not named.
    for (name, text) in sentences(&names(20))
        .into_iter()
        .filter(|(n, _)| *n != "escape")
    {
        assert!(
            text.contains("f19.rs") && !text.contains("more"),
            "{name}: {text}"
        );
    }
    for (name, text) in sentences(&names(21))
        .into_iter()
        .filter(|(n, _)| *n != "escape")
    {
        assert!(
            text.contains("and 1 more") && !text.contains("f20.rs"),
            "{name}: {text}"
        );
    }
}

#[test]
fn the_watch_counts_the_names_it_cuts_at_ten() {
    let text = Escape {
        place: "main".into(),
        names: names(14),
    }
    .sentence();
    assert!(
        text.contains("f09.rs") && !text.contains("f10.rs"),
        "{text}"
    );
    assert!(text.contains("and 4 more"), "{text}");
}

#[test]
fn the_count_is_said_in_every_language_and_one_other_is_singular() {
    for locale in LOCALES {
        let many = with_locale(locale, || listed(&names(14), 10));
        let one = with_locale(locale, || listed(&names(11), 10));
        let none = with_locale(locale, || listed(&names(10), 10));
        assert!(
            many.contains('4') && !many.contains('{') && !many.contains("more"),
            "{locale:?}: {many}"
        );
        assert!(
            one.contains("f09.rs") && !one.contains("f10.rs") && !one.contains('{'),
            "{locale:?}: {one}"
        );
        assert!(!one.contains("more") && one != none, "{locale:?}: {one}");
        assert!(none.ends_with("f09.rs"), "{locale:?}: {none}");
    }
    let fr = with_locale(Locale::Fr, || listed(&names(11), 10));
    assert!(fr.ends_with("et 1 autre"), "{fr}");
    let it = with_locale(Locale::It, || listed(&names(11), 10));
    assert!(it.ends_with("e un altro"), "{it}");
    let frs = with_locale(Locale::Fr, || listed(&names(14), 10));
    assert!(frs.ends_with("et 4 autres"), "{frs}");
    for locale in LOCALES {
        for (name, text) in with_locale(locale, || sentences(&names(25))) {
            assert!(
                text.contains('5') && !text.contains('{') && !text.contains("more"),
                "{locale:?} {name}: {text}"
            );
        }
    }
}
