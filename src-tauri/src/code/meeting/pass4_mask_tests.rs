//! The fourth pass of lot C8.4 (counter-review `audit-c84`, third pass,
//! b5 and b6): the masker. Each decision of the pilot, a test that fails on
//! `29857e56d`, written against the API that commit already had
//! (`spec::mask_turns`, `spec::mask_said`, `propose::prompt`).
//!
//! - b5: at the seam of two turns, failing closed takes only the words
//!   with a key's form; a word of the dictionary ("Never", "Not") is never
//!   masked, the way back included.
//! - b6: the masker reads full width and zero width as their plain forms,
//!   a key read in groups of four, and the third piece of a key cut over
//!   three turns.

use crate::code::auto::mask::MASK;
use crate::longform::chunk::Turn;

use super::spec;

fn turn(index: usize, text: &str) -> Turn {
    Turn {
        index,
        source: Some("mic".into()),
        start_ms: Some(i64::try_from(index).unwrap() * 60_000),
        end_ms: Some(i64::try_from(index).unwrap() * 60_000 + 30_000),
        text: text.into(),
    }
}

fn turns(said: &[&str]) -> Vec<String> {
    let turns: Vec<Turn> = said
        .iter()
        .enumerate()
        .map(|(index, text)| turn(index, text))
        .collect();
    spec::mask_turns(&turns)
}

/// What the model reads of the meeting: the body `propose::prompt` sends.
fn to_the_model(said: &[&str]) -> String {
    let turns: Vec<Turn> = said
        .iter()
        .enumerate()
        .map(|(index, text)| turn(index, text))
        .collect();
    super::propose::prompt("Export sync", &turns, &[], "n").user
}

/// The pieces of `pieces` that reach the model.
fn left<'a>(said: &[&str], pieces: &[&'a str]) -> Vec<&'a str> {
    let sent = to_the_model(said);
    pieces
        .iter()
        .copied()
        .filter(|piece| sent.contains(piece))
        .collect()
}

const STAGING: &str = "The staging key is sk-proj-ABCDEFGH12345678";

// ---------------------------------------------------------------------------
// b5: the word after a key
// ---------------------------------------------------------------------------

/// After a key, the next turn's first word is the person's when it has no
/// key's form: the negation stays, and the model does not read the
/// contrary. The key itself is masked.
#[test]
fn the_word_after_a_key_is_kept_when_it_has_no_key_form() {
    for said in [
        "Never deploy on Friday.",
        "Not on main, on a branch.",
        "Then we test on Monday.",
        "never deploy on Friday.",
    ] {
        let out = turns(&[STAGING, said]);
        assert_eq!(out[1], said, "{out:?}");
        assert!(!out[0].contains("ABCDEFGH12345678"), "{out:?}");
        assert!(out[0].contains(MASK), "{out:?}");
        assert!(out[0].starts_with("The staging key is"), "{out:?}");
        assert!(
            to_the_model(&[STAGING, said]).contains(&format!("[t:1] {said}")),
            "{said}"
        );
    }
}

/// What the seam still takes, failing closed: a half with a key's form,
/// whatever it is alone (a digit, a credential's start, letters in mixed
/// case), with a stop after it or quotes around it.
#[test]
fn a_half_with_a_key_form_is_still_masked_at_the_seam() {
    for (name, tail, head) in [
        // A half of letters only, in mixed case (24 + 20, 20 + 24).
        ("24+20", "ABCDEFGH12345678ijklmnop", "QRSTuvwxYZabCDefGHij"),
        ("20+24", "QRSTuvwxYZabCDefGHij", "ABCDEFGH12345678ijklmnop"),
        ("short head", "sk-proj-SPLITKEY01", "Zq9"),
        ("digit head", "sk-proj-SPLITKEY01", "48213"),
        // A credential's start in small letters only: its form is the
        // prefix (the house's masker does not know `gho_`).
        ("prefix tail", "gho_abcdefghijkl", "mnop1234qrst"),
        (
            "stop after the tail",
            "ABCDEFGH12345678ijklmnop.",
            "QRSTuvwxYZabCDefGHij",
        ),
        (
            "quoted head",
            "ABCDEFGH12345678ijklmnop",
            "\"QRSTuvwxYZabCDefGHij\"",
        ),
    ] {
        let said = [
            format!("The key is {tail}"),
            format!("{head} and that is it."),
        ];
        let said: Vec<&str> = said.iter().map(String::as_str).collect();
        let out = turns(&said);
        let core = |word: &str| word.trim_matches(['.', '"']).to_string();
        assert!(!out[0].contains(&core(tail)), "{name}: {out:?}");
        assert!(!out[1].contains(&core(head)), "{name}: {out:?}");
        assert!(out[0].starts_with("The key is"), "{name}: {out:?}");
        assert!(out[1].ends_with("and that is it."), "{name}: {out:?}");
        assert!(
            left(&said, &[&core(tail), &core(head)]).is_empty(),
            "{name}"
        );
    }
}

/// The way back: a turn that opens on what its masking hides takes the
/// previous turn's last word only when that word has a key's form. "never"
/// stays; "Zq9x" goes.
#[test]
fn the_way_back_takes_only_a_word_with_a_key_form() {
    for (before, after) in [
        ("We will never", "Q W E R 7 7 3 1 is the code."),
        ("Not on Friday", "Q W E R 7 7 3 1 is the code."),
        ("We said Never", "s k F A K E 0 1 2 3 then."),
    ] {
        let out = turns(&[before, after]);
        assert_eq!(out[0], before, "{out:?}");
        assert!(out[1].starts_with(MASK), "{out:?}");
    }
    let out = turns(&[
        "The key starts with Zq9x",
        "Q W E R 7 7 3 1 and that is it.",
    ]);
    assert!(!out[0].contains("Zq9x"), "{out:?}");
    assert!(out[0].starts_with("The key starts with"), "{out:?}");
}

// ---------------------------------------------------------------------------
// b6: the forms that still left
// ---------------------------------------------------------------------------

/// Full width and zero width are read as their plain forms: the key is
/// masked, and what the person reads keeps its case (the masked text is
/// shown and sent, never lowercased).
#[test]
fn full_width_and_zero_width_keys_are_masked() {
    for (name, said, piece) in [
        (
            "full width",
            "The key is ｓｋ－ｐｒｏｊ－ＦＵＬＬ０１２３４５６７８９ａｂｃｄｅｆ.",
            "０１２３４５６７８９",
        ),
        (
            "zero width",
            "The key is sk-proj-ZW\u{200b}0123456789abcdef\u{200b}ZWZW.",
            "0123456789abcdef",
        ),
        (
            "zero width, no prefix",
            "The key is Zx81Qp0r7T\u{200d}aMw3Ky9Lc2Bv5N.",
            "Zx81Qp0r7T",
        ),
    ] {
        let out = spec::mask_said(said);
        // The house's `[masked]`, or the log redactor's `[redacted]` it
        // runs first.
        assert!(
            out.contains(MASK) || out.contains("[redacted]"),
            "{name}: {out}"
        );
        assert!(out.starts_with("The key is"), "{name}: {out}");
        let plain: String = piece
            .chars()
            .map(|ch| {
                char::from_u32(u32::from(ch).wrapping_sub(0xfee0))
                    .filter(char::is_ascii_alphanumeric)
                    .unwrap_or(ch)
            })
            .collect();
        assert!(
            !out.contains(piece) && !out.contains(&plain),
            "{name}: {out}"
        );
        assert!(left(&[said], &[piece, &plain]).is_empty(), "{name}");
    }
    // A key cut at a seam, in full width.
    let said = [
        "The key is ｓｋ－ｐｒｏｊ－ＡＢＣＤ",
        "１２３４ｅｆｇｈ and done.",
    ];
    let out = turns(&said);
    assert!(
        out.iter()
            .all(|turn| !turn.contains("1234efgh") && !turn.contains("１２３４")),
        "{out:?}"
    );
    assert!(out[1].ends_with("and done."), "{out:?}");
    // The witness: an ordinary sentence in full width is read in its plain
    // form, its case kept.
    assert_eq!(
        spec::mask_said("Ｔｈｅ ｅｘｐｏｒｔ ｗｏｒｋｓ."),
        "The export works."
    );
    assert_eq!(
        spec::mask_said("We ship on\u{200b} Friday."),
        "We ship on Friday."
    );
}

/// A key read in groups of four, the way one dictates a key, is masked
/// whole; a sentence of four-letter words is not.
#[test]
fn a_key_read_in_groups_of_four_is_masked_whole() {
    for (said, pieces) in [
        (
            "The token reads ABCD EFGH 1234 5678 ijkl mnop QRST uvwx.",
            vec![
                "ABCD", "EFGH", "1234", "5678", "ijkl", "mnop", "QRST", "uvwx",
            ],
        ),
        (
            "It is sk-proj then ABCD EFGH 1234 5678 ijkl mnop.",
            vec!["ABCD", "EFGH", "1234", "5678", "ijkl", "mnop"],
        ),
        (
            "Read it: a7Bx 9kQ2 mm3P z0z0, thanks.",
            vec!["a7Bx", "9kQ2", "mm3P", "z0z0"],
        ),
    ] {
        let out = spec::mask_said(said);
        assert!(out.contains(MASK), "{said}: {out}");
        for piece in &pieces {
            assert!(!out.contains(piece), "{said}: {out}");
        }
        assert!(left(&[said], &pieces).is_empty(), "{said}");
    }
    assert_eq!(
        spec::mask_said("Read it: a7Bx 9kQ2 mm3P z0z0, thanks."),
        format!("Read it: {MASK}, thanks.")
    );
    // The witnesses: four-letter words without a digit, and a run of three.
    for plain in [
        "We ship on Friday",
        "They said that this will work",
        "When they want help, they call Anna.",
        "We ship 2026 with us.",
    ] {
        assert_eq!(spec::mask_said(plain), plain);
        assert!(to_the_model(&[plain]).contains(&format!("[t:0] {plain}")));
    }
}

/// A key cut over three turns: the third piece is masked too, the seam
/// reading what was said rather than a turn a seam already replaced.
#[test]
fn a_key_cut_over_three_turns_is_masked_in_all_three() {
    for (name, said, pieces) in [
        (
            "the audit's",
            [
                "The key is sk-proj-AAAA1111",
                "BBBB2222CCCC3333",
                "DDDDeeee and done.",
            ],
            ["AAAA1111", "BBBB2222CCCC3333", "DDDDeeee"],
        ),
        // A short middle: only the three turns together are a key.
        (
            "short middle",
            ["The key is sk-proj-AAAA", "1111", "BBBBcccc and done."],
            ["AAAA", "1111", "BBBBcccc"],
        ),
    ] {
        let out = turns(&said);
        for piece in pieces {
            assert!(
                out.iter().all(|turn| !turn.contains(piece)),
                "{name}: {out:?}"
            );
        }
        assert!(out[0].starts_with("The key is"), "{name}: {out:?}");
        assert!(out[2].ends_with("and done."), "{name}: {out:?}");
        assert!(left(&said, &pieces).is_empty(), "{name}");
    }
    // The witness: three ordinary turns, the middle one a single word.
    let out = turns(&["We ship on Friday", "maybe", "Monday then."]);
    assert_eq!(out, ["We ship on Friday", "maybe", "Monday then."]);
}

// ---------------------------------------------------------------------------
// Fifth pass (counter-review `audit-c84`, fourth pass)
// ---------------------------------------------------------------------------

/// b1, the audit's `n-two-turns-apart`: the rest of a key said two turns
/// after it, another turn between them, is masked too; the turn between
/// is left as it was said.
#[test]
fn the_rest_of_a_key_said_two_turns_later_is_masked() {
    let said = [
        "The key is sk-proj-APART0123",
        "We also talked about lunch.",
        "the end of it is 4567abcdefAPARTXYZ.",
    ];
    assert_eq!(
        left(&said, &["APART0123", "4567abcdefAPARTXYZ"]),
        Vec::<&str>::new()
    );
    let out = turns(&said);
    assert_eq!(out[1], "We also talked about lunch.");
    assert!(out[2].contains(MASK), "{out:?}");
    // The memory holds the key's turn and the two after it; a mixed word
    // three turns later is ordinary speech again.
    let out = turns(&[
        "The key is sk-proj-APART0123",
        "We also talked about lunch.",
        "And the weather.",
        "Ticket ABC123DEF456 is closed.",
    ]);
    assert!(out[3].contains("ABC123DEF456"), "{out:?}");
}

/// b5, the audit's MS1: at a seam whose joint is a key, a word of the
/// dictionary in capitals stays whole ("NEVER", "NOT", "OK").
#[test]
fn the_seam_keeps_a_word_of_the_dictionary_in_capitals() {
    let key = "The staging key is sk-proj-ABCDEFGH12345678";
    for said in [
        "NEVER deploy on Friday.",
        "NOT on main.",
        "OK then.",
        "DON'T deploy.",
    ] {
        let out = turns(&[key, said]);
        assert_eq!(out[1], said, "{out:?}");
        assert!(!out[0].contains("ABCDEFGH12345678"), "{out:?}");
    }
}

/// b5, the audit's MS3: the word of the dictionary just BEFORE a key cut at
/// the seam stays whole, and the key goes.
#[test]
fn the_seam_keeps_the_word_of_the_dictionary_before_a_key() {
    for tail in ["Remember, never", "Remember, NEVER", "We do not"] {
        let out = turns(&[tail, "sk-proj-ABCDEFGH12345678 must not leak."]);
        assert_eq!(out[0], tail, "{out:?}");
        assert!(!out[1].contains("ABCDEFGH12345678"), "{out:?}");
    }
}
