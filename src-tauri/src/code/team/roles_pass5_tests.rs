//! The confidential team's seats, held to a property that does not read the code under test
//! (C7.7 pass 5, B9). The fourth audit found the author's property circular: it read each model's
//! declaration through `Catalog::is_private`, the very function the roster uses, so a roster that
//! fell back on the frozen table for a model the live catalog is silent about passed it. Here the
//! declaration is read in the test's own table, and the rule is spelled out in the test.
//! (Property after the audit's `aud4_no_confidential_seat_is_ever_on_a_model_not_declared_private`.)

use std::collections::{BTreeMap, BTreeSet};

use super::*;

struct Rng(u64);
impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn candidates(roles: &Roles, composition: &str) -> Vec<String> {
    let found = roles.composition(composition).unwrap();
    let mut out: BTreeSet<String> = BTreeSet::new();
    for role in ROLE_IDS {
        for model in found.candidates_of(role) {
            out.insert(model.clone());
        }
    }
    out.into_iter().collect()
}

fn slot_list(roles: &Roles, composition: &str) -> Vec<String> {
    let found = roles.composition(composition).unwrap();
    let mut out = Vec::new();
    for role in ROLE_IDS {
        let count = found.models[*role].len();
        for index in 0..count {
            out.push(slot_name(role, index, count));
        }
    }
    out
}

const DECLARATIONS: [Option<&str>; 9] = [
    Some("private"),
    Some("e2ee"),
    Some("anonymized"),
    Some("Private"),
    Some("private "),
    Some("E2EE"),
    Some(""),
    Some("none"),
    None,
];

fn is_declared_ok(value: Option<&str>) -> bool {
    matches!(value, Some("private" | "e2ee"))
}

/// Over hostile declarations, extra served ids and hostile pins: an Ok confidential roster never
/// seats a model that the catalog does not declare exactly `private` or `e2ee`, and a model the
/// catalog is silent about is never taken as private from the frozen table.
#[test]
fn no_confidential_seat_is_ever_on_a_model_the_catalog_does_not_declare_private() {
    let roles = Roles::shipped().unwrap();
    let family_ids: Vec<String> = FAMILY_TABLE.as_ref().unwrap().keys().cloned().collect();
    let cands = candidates(&roles, CONFIDENTIAL);
    let slots = slot_list(&roles, CONFIDENTIAL);
    let mut rng = Rng(0xA4A4_1234_5678_9ABC);
    let (mut oks, mut errs, mut pinned_ok, mut fell) = (0usize, 0usize, 0usize, 0usize);
    for _ in 0..40_000 {
        let mut served: BTreeMap<String, Option<String>> = BTreeMap::new();
        for id in cands.iter().chain(family_ids.iter()) {
            // ~25 % not served, the rest a hostile declaration.
            if rng.below(100) < 25 {
                continue;
            }
            // Candidates are mostly private so that rosters exist.
            let dec = if cands.contains(id) && rng.below(100) < 60 {
                Some("private")
            } else {
                DECLARATIONS[rng.below(DECLARATIONS.len())]
            };
            served.insert(id.clone(), dec.map(str::to_string));
        }
        let catalog = Catalog::new(served.clone());
        if catalog.is_empty() {
            continue;
        }
        let mut pins = BTreeMap::new();
        for _ in 0..rng.below(3) {
            let slot = slots[rng.below(slots.len())].clone();
            let base = if rng.below(2) == 0 {
                family_ids[rng.below(family_ids.len())].clone()
            } else {
                cands[rng.below(cands.len())].clone()
            };
            let model = match rng.below(6) {
                0 => format!("{base}@reasoning-effort=high"),
                1 => format!(" {base}"),
                2 => format!("{base} "),
                3 => base.to_uppercase(),
                _ => base,
            };
            pins.insert(slot, model);
        }
        match roles.roster(CONFIDENTIAL, &pins, &catalog) {
            Ok(roster) => {
                oks += 1;
                for seat in &roster.seats {
                    let dec = served.get(&seat.model).map(|d| d.as_deref());
                    assert!(
                        matches!(dec, Some(d) if is_declared_ok(d)),
                        "seat {} on {} declared {:?}",
                        seat.slot,
                        seat.model,
                        dec
                    );
                    fell += usize::from(seat.planned.is_some());
                }
                pinned_ok += pins.len();
            }
            Err(_) => errs += 1,
        }
    }
    assert!(oks > 200 && errs > 200 && fell > 100, "{oks} {errs} {fell}");
    let _ = pinned_ok;
}

/// A model the live catalog serves with no declaration is not private, whatever the frozen table
/// says of it (the case the mutant "falls back on the frozen table" opens).
#[test]
fn a_silent_live_declaration_is_never_read_from_the_frozen_table() {
    let roles = Roles::shipped().unwrap();
    let tabled_private: Vec<String> = candidates(&roles, CONFIDENTIAL)
        .into_iter()
        .filter(|id| tabled_privacy(id).is_some_and(|p| is_declared_ok(Some(p))))
        .collect();
    assert!(!tabled_private.is_empty());
    // Every candidate is served, none declares anything: no seat may be placed.
    let silent = Catalog::new(
        candidates(&roles, CONFIDENTIAL)
            .into_iter()
            .map(|id| (id, None)),
    );
    for id in &tabled_private {
        assert!(!silent.is_private(id), "{id}");
    }
    let got = roles.roster(CONFIDENTIAL, &BTreeMap::new(), &silent);
    assert!(got.is_err(), "{got:?}");
}

fn real_catalog() -> Catalog {
    let file: serde_json::Value = serde_json::from_str(PRIVACY_TABLE).unwrap();
    Catalog::new(
        file["models"]
            .as_object()
            .unwrap()
            .iter()
            .map(|(id, entry)| {
                (
                    id.clone(),
                    Some(entry["privacy"].as_str().unwrap().to_string()),
                )
            }),
    )
}

/// B12: a first model still served but no longer declared private is told apart from one the
/// operator no longer serves, and a pin says neither.
#[test]
fn a_seat_says_why_it_stands_in_for_the_first_model() {
    let roles = Roles::shipped().unwrap();
    let base = real_catalog();
    let first = "kimi-k3-1-pro";
    assert!(
        base.is_private(first),
        "the shipped first builder is private today"
    );
    let seat_of = |catalog: &Catalog| {
        let roster = roles
            .roster(CONFIDENTIAL, &BTreeMap::new(), catalog)
            .unwrap();
        roster
            .seats
            .iter()
            .find(|seat| seat.slot == "builder")
            .cloned()
            .unwrap()
    };
    // Served, but anonymized now: the confidentiality is the reason.
    let mut demoted = base.clone();
    demoted = Catalog::new(demoted.served.iter().map(|(id, p)| {
        let p = if id == first {
            Some("anonymized".to_string())
        } else {
            p.clone()
        };
        (id.clone(), p)
    }));
    let seat = seat_of(&demoted);
    assert_eq!(seat.planned.as_deref(), Some(first));
    assert_eq!(seat.planned_reason, Some("not_private"));
    // Gone from the catalog: not served.
    let gone = Catalog::new(
        base.served
            .iter()
            .filter(|(id, _)| id.as_str() != first)
            .map(|(id, p)| (id.clone(), p.clone())),
    );
    let seat = seat_of(&gone);
    assert_eq!(seat.planned.as_deref(), Some(first));
    assert_eq!(seat.planned_reason, Some("not_served"));
    // On its first model: neither.
    let seat = seat_of(&base);
    assert_eq!((seat.planned, seat.planned_reason), (None, None));
    let json = serde_json::to_value(
        roles
            .roster(CONFIDENTIAL, &BTreeMap::new(), &demoted)
            .unwrap(),
    )
    .unwrap();
    assert_eq!(json["seats"][1]["plannedReason"], "not_private");
}

/// B14: the privacy file and the family table say the same models. Every model the family table
/// places is either in `models` (served, with its declaration) or in `notServed` (the operator's
/// catalog did not know it when the file was made), never both and never neither, and `notServed`
/// holds nothing the family table does not place. `scripts/code-team-privacy.mjs` writes the file
/// from the public catalog, so a model added to either side is a red test until it is run.
#[test]
fn privacy_file_covers_every_family_model() {
    let file: serde_json::Value = serde_json::from_str(PRIVACY_TABLE).unwrap();
    let served: BTreeSet<String> = file["models"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect();
    let not_served: BTreeSet<String> = file["notServed"]
        .as_array()
        .unwrap()
        .iter()
        .map(|id| id.as_str().unwrap().to_string())
        .collect();
    let placed: BTreeSet<String> = FAMILY_TABLE.as_ref().unwrap().keys().cloned().collect();
    assert_eq!(
        file["notServed"].as_array().unwrap().len(),
        not_served.len(),
        "a model is listed twice in notServed"
    );
    assert!(
        served.is_disjoint(&not_served),
        "{:?}",
        served.intersection(&not_served)
    );
    let missing: Vec<&String> = placed
        .iter()
        .filter(|id| !served.contains(*id) && !not_served.contains(*id))
        .collect();
    assert!(
        missing.is_empty(),
        "family models with no row in privacy.json (run scripts/code-team-privacy.mjs): {missing:?}"
    );
    let stray: Vec<&String> = not_served
        .iter()
        .filter(|id| !placed.contains(*id))
        .collect();
    assert!(
        stray.is_empty(),
        "notServed names a model no family places: {stray:?}"
    );
    // The two lists the script reads are the lists the code reads.
    for id in &served {
        assert!(tabled_privacy(id).is_some(), "{id}");
    }
    for id in &not_served {
        assert!(tabled_privacy(id).is_none(), "{id}");
    }
}
