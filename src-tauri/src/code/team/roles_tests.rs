//! The roles as data (lot C7.1): the shipped file, every refusal of
//! `validate`, and the strictest role.

use std::collections::BTreeMap;

use serde_json::Value;

use super::*;

fn shipped_json() -> Value {
    serde_json::from_str(SHIPPED).unwrap()
}

fn parse_value(value: &Value) -> Result<Roles, AppError> {
    Roles::parse(&value.to_string())
}

fn role_mut<'a>(value: &'a mut Value, id: &str) -> &'a mut Value {
    value["roles"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .find(|role| role["id"] == id)
        .unwrap()
}

#[test]
fn the_shipped_roles_validate_and_name_five_roles() {
    let roles = Roles::shipped().unwrap();
    let ids: Vec<&str> = roles.roles.iter().map(|role| role.id.as_str()).collect();
    assert_eq!(ids, ROLE_IDS);
    // Three sessions call tools; the two council seats hold none.
    for role in &roles.roles {
        assert_eq!(
            role.session,
            role.id != "objection" && role.id != "verdict",
            "{}",
            role.id
        );
        assert_eq!(role.session, !role.tools.is_empty(), "{}", role.id);
    }
    // One writer: the builder alone is in Build.
    let build: Vec<&str> = roles
        .roles
        .iter()
        .filter(|role| role.mode == RoleMode::Build)
        .map(|role| role.id.as_str())
        .collect();
    assert_eq!(build, vec!["builder"]);
    let ids: Vec<&str> = roles.compositions.iter().map(|c| c.id.as_str()).collect();
    assert_eq!(ids, vec!["confidential", "power"]);
}

#[test]
fn the_shipped_models_are_in_the_published_catalog() {
    // The website's frozen catalog is the closest list of what Carpe Diem
    // serves that a test can read.
    let snapshot: Value =
        serde_json::from_str(include_str!("../../../../website/src/models/snapshot.json")).unwrap();
    let ids: Vec<String> = snapshot["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|model| model["id"].as_str().map(str::to_string))
        .collect();
    let roles = Roles::shipped().unwrap();
    for composition in &roles.compositions {
        let roster = roles
            .roster(&composition.id, &BTreeMap::new(), &served(&ids))
            .unwrap();
        assert_eq!(roster.seats.len(), 7, "{}", composition.id);
    }
}

#[test]
fn each_composition_keeps_the_family_constraints_and_reports_reuse() {
    let roles = Roles::shipped().unwrap();
    for id in ["confidential", "power"] {
        let roster = roles
            .roster(id, &BTreeMap::new(), &Catalog::default())
            .unwrap();
        let family = |role: &str| -> Vec<String> {
            roster
                .seats
                .iter()
                .filter(|seat| seat.role == role)
                .map(|seat| seat.family.clone())
                .collect()
        };
        let builder = family("builder");
        assert!(
            family("verdict").iter().all(|f| !builder.contains(f)),
            "{id}"
        );
        assert!(
            family("check_author").iter().all(|f| !builder.contains(f)),
            "{id}"
        );
        assert!(
            family("objection")
                .iter()
                .all(|f| !family("check_author").contains(f)),
            "{id}"
        );
    }
    // Confidential reuses grok and glm and deepseek between seats, and says so.
    let roster = roles
        .roster("confidential", &BTreeMap::new(), &Catalog::default())
        .unwrap();
    assert_eq!(roster.reused_families, vec!["deepseek", "glm", "grok"]);
    let slots: Vec<&str> = roster.seats.iter().map(|seat| seat.slot.as_str()).collect();
    assert_eq!(
        slots,
        vec![
            "lead",
            "builder",
            "check_author",
            "objection",
            "verdict_1",
            "verdict_2",
            "verdict_3"
        ]
    );
}

#[test]
fn an_unknown_tool_is_refused() {
    let mut value = shipped_json();
    role_mut(&mut value, "lead")["tools"]
        .as_array_mut()
        .unwrap()
        .push("browser_navigate".into());
    let error = parse_value(&value).unwrap_err();
    assert!(error.message.contains("unknown tool"), "{}", error.message);
    // An MCP tool under a spelling the runtime does not give.
    let mut value = shipped_json();
    role_mut(&mut value, "builder")["tools"]
        .as_array_mut()
        .unwrap()
        .push("mcp_subrosa_code_symbols".into());
    assert!(parse_value(&value).is_err());
}

#[test]
fn a_tool_no_team_role_holds_is_refused() {
    for tool in NEVER_TOOLS {
        let mut value = shipped_json();
        role_mut(&mut value, "builder")["tools"]
            .as_array_mut()
            .unwrap()
            .push((*tool).into());
        let error = parse_value(&value).unwrap_err();
        assert!(
            error.message.contains("may not hold"),
            "{tool}: {}",
            error.message
        );
    }
}

#[test]
fn a_plan_role_that_runs_something_or_a_second_writer_is_refused() {
    let mut value = shipped_json();
    role_mut(&mut value, "lead")["tools"]
        .as_array_mut()
        .unwrap()
        .push("terminal".into());
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    role_mut(&mut value, "check_author")["mode"] = "build".into();
    let error = parse_value(&value).unwrap_err();
    assert!(
        error.message.contains("Only the builder"),
        "{}",
        error.message
    );
    // A council seat holding a tool.
    let mut value = shipped_json();
    role_mut(&mut value, "verdict")["tools"] = serde_json::json!(["read_file"]);
    assert!(parse_value(&value).is_err());
    // A tool twice.
    let mut value = shipped_json();
    role_mut(&mut value, "lead")["tools"]
        .as_array_mut()
        .unwrap()
        .push("read_file".into());
    assert!(parse_value(&value).is_err());
}

#[test]
fn a_missing_repeated_or_unknown_role_is_refused() {
    let mut value = shipped_json();
    value["roles"].as_array_mut().unwrap().pop();
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    role_mut(&mut value, "objection")["id"] = "builder".into();
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    role_mut(&mut value, "objection")["id"] = "reviewer".into();
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    value["version"] = 2.into();
    assert!(parse_value(&value).is_err());
    // A field this app does not read.
    let mut value = shipped_json();
    role_mut(&mut value, "lead")["allowEverything"] = true.into();
    assert!(parse_value(&value).is_err());
    // A family constraint on itself or on nobody.
    let mut value = shipped_json();
    role_mut(&mut value, "verdict")["distinctFrom"] = serde_json::json!(["verdict"]);
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    role_mut(&mut value, "verdict")["distinctFrom"] = serde_json::json!(["author"]);
    assert!(parse_value(&value).is_err());
}

#[test]
fn a_composition_on_a_forbidden_family_is_refused() {
    // The verdict on the builder's family.
    let mut value = shipped_json();
    value["compositions"][1]["models"]["verdict"][1] = "kimi-k2-6".into();
    let error = parse_value(&value).unwrap_err();
    assert_eq!(error.code, "code_team_family_forbidden");
    // The check author on it.
    let mut value = shipped_json();
    value["compositions"][0]["models"]["check_author"][0] = "kimi-k2-7-code".into();
    assert_eq!(
        parse_value(&value).unwrap_err().code,
        "code_team_family_forbidden"
    );
    // The objection on the check author's.
    let mut value = shipped_json();
    value["compositions"][0]["models"]["objection"][0] = "grok-build-0-1".into();
    assert_eq!(
        parse_value(&value).unwrap_err().code,
        "code_team_family_forbidden"
    );
    // A seat missing, a seat too many, a model that is no id.
    let mut value = shipped_json();
    value["compositions"][0]["models"]["verdict"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    value["compositions"][0]["models"]["lead"]
        .as_array_mut()
        .unwrap()
        .push("claude-opus-5-5".into());
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    value["compositions"][0]["models"]["lead"][0] = "".into();
    assert!(parse_value(&value).is_err());
}

#[test]
fn the_strictest_role_is_held_by_every_role_and_holds_nothing() {
    let roles = Roles::shipped().unwrap();
    let strictest = roles.strictest();
    assert!(strictest.tools.is_empty());
    assert_eq!(strictest.mode, RoleMode::Plan);
    // A property, over every tool the app knows and a few it does not: the
    // strictest allows a tool only if every role does.
    for tool in KNOWN_TOOLS
        .iter()
        .chain(["memory", "browser_navigate", ""].iter())
    {
        if strictest.allows(tool) {
            assert!(roles.roles.iter().all(|role| role.allows(tool)), "{tool}");
        }
    }
    // Even with a tool shared by every session role, the council seats keep
    // it out.
    assert!(!strictest.allows("read_file"));
}

#[test]
fn a_roster_refuses_a_pin_off_the_catalog_and_an_unknown_seat() {
    let roles = Roles::shipped().unwrap();
    let mut pins = BTreeMap::new();
    pins.insert("lead".to_string(), "zai-org-glm-5-1".to_string());
    let catalog = Catalog::new([("zai-org-glm-5-2".to_string(), Some("private".to_string()))]);
    assert_eq!(
        roles
            .roster("confidential", &pins, &catalog)
            .unwrap_err()
            .code,
        "code_team_model_unavailable"
    );
    let mut pins = BTreeMap::new();
    pins.insert("verdict".to_string(), "deepseek-v4-pro".to_string());
    assert!(
        roles
            .roster("confidential", &pins, &Catalog::default())
            .is_err(),
        "verdict has three seats, verdict_1..3"
    );
    assert_eq!(parse_slot("verdict_3"), Some(("verdict", 2)));
    assert_eq!(parse_slot("verdict_0"), None);
    assert_eq!(parse_slot("verdict_10"), None);
    let mut pins = BTreeMap::new();
    pins.insert("lead_1".to_string(), "zai-org-glm-5-2".to_string());
    assert!(
        roles
            .roster("confidential", &pins, &Catalog::default())
            .is_err(),
        "one name per seat"
    );
}

#[test]
fn every_text_model_of_the_frozen_catalog_has_a_family() {
    // Fails the build the day the catalog gains a text model nobody placed
    // (the audit's M3): its seat would then be refused, never guessed.
    let snapshot: Value =
        serde_json::from_str(include_str!("../../../../website/src/models/snapshot.json")).unwrap();
    let table = family_table(FAMILIES).unwrap();
    let missing: Vec<&str> = snapshot["models"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|model| model["type"] == "text")
        .filter_map(|model| model["id"].as_str())
        .filter(|id| !table.contains_key(*id))
        .collect();
    assert!(missing.is_empty(), "no family for {missing:?}");
    // An id in two families is refused when the table is read.
    assert!(family_table(r#"{"version": 1, "families": {"a": ["x"], "b": ["x"]}}"#).is_err());
    assert!(family_table(r#"{"version": 2, "families": {}}"#).is_err());
}

#[test]
fn the_same_weights_under_another_name_are_one_family() {
    // The audit's pairs: a fine-tune is in its base model's family.
    let roles = Roles::shipped().unwrap();
    for (builder, verdict) in [
        ("llama-3.3-70b", "hermes-3-llama-3.1-405b"),
        ("zai-org-glm-5-2", "olafangensan-glm-4.7-flash-heretic"),
        ("mistral-small-3-2-24b-instruct", "venice-uncensored-1-2"),
        ("kimi-k2-7-code", "e2ee-kimi-k2-6"),
        ("zai-org-glm-5-2", "aion-labs-aion-3-5"),
    ] {
        assert_eq!(
            family_of(builder),
            family_of(verdict),
            "{builder} / {verdict}"
        );
        let mut pins = BTreeMap::new();
        pins.insert("builder".to_string(), builder.to_string());
        pins.insert("verdict_1".to_string(), verdict.to_string());
        let error = roles
            .roster("power", &pins, &Catalog::default())
            .unwrap_err();
        assert_eq!(
            error.code, "code_team_family_forbidden",
            "{builder} / {verdict}"
        );
    }
}

#[test]
fn a_model_no_family_places_is_refused_never_guessed() {
    let roles = Roles::shipped().unwrap();
    for model in ["nouveau-modele-xyz", "kimi-k9-unknown", "llama"] {
        assert_eq!(family_of(model), None, "{model}");
        let mut pins = BTreeMap::new();
        pins.insert("lead".to_string(), model.to_string());
        assert_eq!(
            roles
                .roster("power", &pins, &Catalog::default())
                .unwrap_err()
                .code,
            "code_team_model_unknown",
            "{model}"
        );
    }
    assert_eq!(family_of("provider/kimi-k2-7-code"), Some("kimi"));
}

#[test]
fn the_file_must_carry_the_plans_three_constraints() {
    for (role, other) in REQUIRED_CONSTRAINTS {
        let mut value = shipped_json();
        let constraints = role_mut(&mut value, role)["distinctFrom"]
            .as_array_mut()
            .unwrap();
        constraints.retain(|named| named != other);
        let error = parse_value(&value).unwrap_err();
        assert!(
            error.message.contains("must never run"),
            "{role}: {}",
            error.message
        );
    }
}

// --- Fallbacks: a seat's candidates, in order (2026-12-03) ----------------------------------

/// The catalog of `ids` as the operator declared them on 2026-12-04 (an id
/// the table does not know is declared private: these tests are about
/// something else than the privacy).
fn served(ids: &[String]) -> Catalog {
    Catalog::new(ids.iter().map(|id| {
        (
            id.clone(),
            Some(tabled_privacy(id).unwrap_or("private").to_string()),
        )
    }))
}

/// Every id the shipped composition names, first candidates and fallbacks.
fn served_by(roles: &Roles, composition: &str) -> Vec<String> {
    let found = roles.composition(composition).unwrap();
    ROLE_IDS
        .iter()
        .flat_map(|role| found.candidates_of(role))
        .cloned()
        .collect()
}

#[test]
fn a_first_candidate_the_catalog_no_longer_serves_gives_way_to_the_next() {
    let roles = Roles::shipped().unwrap();
    let mut catalog = served_by(&roles, "confidential");
    let whole = roles
        .roster("confidential", &BTreeMap::new(), &served(&catalog))
        .unwrap();
    assert_eq!(whole.model_of("builder"), Some("kimi-k3-1-pro"));
    // The operator withdraws the first, then the second.
    catalog.retain(|id| id != "kimi-k3-1-pro");
    let roster = roles
        .roster("confidential", &BTreeMap::new(), &served(&catalog))
        .unwrap();
    assert_eq!(roster.model_of("builder"), Some("kimi-k3"));
    catalog.retain(|id| id != "kimi-k3");
    let roster = roles
        .roster("confidential", &BTreeMap::new(), &served(&catalog))
        .unwrap();
    assert_eq!(roster.model_of("builder"), Some("kimi-k2-6"));
    // A seat of the verdict falls back on its own, the others stay.
    catalog.retain(|id| id != "grok-4-7");
    let roster = roles
        .roster("confidential", &BTreeMap::new(), &served(&catalog))
        .unwrap();
    let verdict: Vec<&str> = roster
        .seats
        .iter()
        .filter(|seat| seat.role == "verdict")
        .map(|seat| seat.model.as_str())
        .collect();
    assert_eq!(
        verdict,
        vec!["deepseek-v4-pro", "grok-4-6", "zai-org-glm-5-2"]
    );
    assert_eq!(roster.model_of("check_author"), Some("grok-4-6"));
}

#[test]
fn no_candidate_served_gives_the_error() {
    let roles = Roles::shipped().unwrap();
    let mut catalog = served_by(&roles, "power");
    let builders: Vec<String> = roles
        .composition("power")
        .unwrap()
        .candidates_of("builder")
        .into_iter()
        .cloned()
        .collect();
    catalog.retain(|id| !builders.contains(id));
    let error = roles
        .roster("power", &BTreeMap::new(), &served(&catalog))
        .unwrap_err();
    assert_eq!(error.code, "code_team_model_unavailable");
    assert_eq!(error.details.unwrap()["role"], "builder");
}

#[test]
fn a_fallback_that_would_share_a_forbidden_family_is_skipped() {
    let roles = Roles::shipped().unwrap();
    let mut catalog = served_by(&roles, "confidential");
    // The check author's first candidate is withdrawn, and the person pinned
    // the builder on grok: the grok fallbacks would share its family.
    catalog.retain(|id| id != "grok-4-7");
    let mut pins = BTreeMap::new();
    pins.insert("builder".to_string(), "grok-4-5".to_string());
    pins.insert("verdict_2".to_string(), "deepseek-v4-pro".to_string());
    let roster = roles
        .roster("confidential", &pins, &served(&catalog))
        .unwrap();
    assert_eq!(roster.model_of("builder"), Some("grok-4-5"));
    assert_eq!(roster.model_of("check_author"), Some("z-ai-glm-5-3"));
}

#[test]
fn a_pin_on_the_family_of_a_served_default_is_refused_not_worked_around() {
    let roles = Roles::shipped().unwrap();
    let mut catalog = served_by(&roles, "confidential");
    catalog.push("kimi-k3".to_string());
    // The check author pinned on kimi while the builder's first candidate is
    // served: the person is told, no seat is moved behind their back.
    let mut pins = BTreeMap::new();
    pins.insert("check_author".to_string(), "kimi-k3".to_string());
    assert_eq!(
        roles
            .roster("confidential", &pins, &served(&catalog))
            .unwrap_err()
            .code,
        "code_team_family_forbidden"
    );
}

#[test]
fn a_pin_the_catalog_does_not_serve_is_an_error_never_a_fallback() {
    let roles = Roles::shipped().unwrap();
    let catalog = served_by(&roles, "confidential");
    let mut pins = BTreeMap::new();
    pins.insert("lead".to_string(), "zai-org-glm-5-1".to_string());
    let error = roles
        .roster("confidential", &pins, &served(&catalog))
        .unwrap_err();
    assert_eq!(error.code, "code_team_model_unavailable");
    assert_eq!(error.details.unwrap()["model"], "zai-org-glm-5-1");
    // Served, the same pin is what the seat runs.
    let mut served_ids = catalog;
    served_ids.push("zai-org-glm-5-1".into());
    let roster = roles
        .roster("confidential", &pins, &served(&served_ids))
        .unwrap();
    assert_eq!(roster.model_of("lead"), Some("zai-org-glm-5-1"));
}

#[test]
fn a_fallback_on_a_forbidden_family_or_an_unknown_one_is_refused_in_the_file() {
    // A check author's fallback on a builder's family.
    let mut value = shipped_json();
    value["compositions"][0]["fallbacks"]["check_author"][0]
        .as_array_mut()
        .unwrap()
        .push("kimi-k3".into());
    assert_eq!(
        parse_value(&value).unwrap_err().code,
        "code_team_family_forbidden"
    );
    // A builder's fallback on the check author's, seen from the other side.
    let mut value = shipped_json();
    value["compositions"][1]["fallbacks"]["builder"][0]
        .as_array_mut()
        .unwrap()
        .push("openai-gpt-54".into());
    assert_eq!(
        parse_value(&value).unwrap_err().code,
        "code_team_family_forbidden"
    );
    // No family placed: refused, never guessed.
    let mut value = shipped_json();
    value["compositions"][0]["fallbacks"]["lead"][0]
        .as_array_mut()
        .unwrap()
        .push("nouveau-modele-xyz".into());
    assert_eq!(
        parse_value(&value).unwrap_err().code,
        "code_team_model_unknown"
    );
    // A fallback list that does not name each seat, a role that is none.
    let mut value = shipped_json();
    value["compositions"][0]["fallbacks"]["verdict"]
        .as_array_mut()
        .unwrap()
        .pop();
    assert!(parse_value(&value).is_err());
    let mut value = shipped_json();
    value["compositions"][0]["fallbacks"]["nobody"] = serde_json::json!([[]]);
    assert!(parse_value(&value).is_err());
}

#[test]
fn the_shipped_defaults_are_not_the_two_models_the_operator_withdrew() {
    let roles = Roles::shipped().unwrap();
    for composition in &roles.compositions {
        for model in served_by(&roles, &composition.id) {
            assert!(
                model != "kimi-k2-7-code" && model != "grok-build-0-1",
                "{}: {model}",
                composition.id
            );
        }
    }
}

#[test]
fn a_fallback_is_also_skipped_for_a_seat_the_person_pinned_on_its_family() {
    let roles = Roles::shipped().unwrap();
    let mut catalog = served_by(&roles, "confidential");
    // The builder's first candidate is withdrawn and the check author pinned
    // on kimi: the builder's kimi fallbacks would share its family.
    catalog.retain(|id| id != "kimi-k3-1-pro");
    let mut pins = BTreeMap::new();
    pins.insert("check_author".to_string(), "kimi-k3".to_string());
    let roster = roles
        .roster("confidential", &pins, &served(&catalog))
        .unwrap();
    assert_eq!(roster.model_of("check_author"), Some("kimi-k3"));
    assert_eq!(
        roster.model_of("builder"),
        Some("qwen3-coder-480b-a35b-instruct-turbo")
    );
}

// --- C7.7 pass 4: a fallback never lowers the confidentiality (audit of 2026-12-04, M1) -------

/// The operator's catalog as the frozen table declares it: every text model, with its privacy.
fn real_catalog() -> Catalog {
    let file: Value = serde_json::from_str(PRIVACY_TABLE).unwrap();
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

fn without(catalog: &Catalog, withdrawn: &[&str]) -> Catalog {
    Catalog::new(
        catalog
            .served
            .iter()
            .filter(|(id, _)| !withdrawn.contains(&id.as_str()))
            .map(|(id, privacy)| (id.clone(), privacy.clone())),
    )
}

fn declared(catalog: &Catalog, model: &str, privacy: &str) -> Catalog {
    let mut next = catalog.clone();
    next.served
        .insert(model.to_string(), Some(privacy.to_string()));
    next
}

fn models_of(roster: &Roster, role: &str) -> Vec<String> {
    roster
        .seats
        .iter()
        .filter(|seat| seat.role == role)
        .map(|seat| seat.model.clone())
        .collect()
}

#[test]
fn every_candidate_of_the_confidential_composition_is_known_and_private_in_the_real_catalog() {
    let roles = Roles::shipped().unwrap();
    let candidates = served_by(&roles, CONFIDENTIAL);
    assert!(candidates.len() >= 20, "{candidates:?}");
    for model in candidates {
        assert_eq!(
            tabled_privacy(&model),
            Some("private"),
            "{model}: the operator does not declare it private, or the table does not know it"
        );
    }
}

#[test]
fn over_the_real_catalog_both_teams_sit_on_their_first_candidates() {
    let roles = Roles::shipped().unwrap();
    let catalog = real_catalog();
    for composition in &roles.compositions {
        let roster = roles
            .roster(&composition.id, &BTreeMap::new(), &catalog)
            .unwrap();
        for seat in &roster.seats {
            assert_eq!(seat.planned, None, "{}: {}", composition.id, seat.slot);
        }
        if composition.id == CONFIDENTIAL {
            for seat in &roster.seats {
                assert!(catalog.is_private(&seat.model), "{}", seat.model);
            }
        }
    }
}

/// The file the audit found accepted: a non-private fallback in the confidential composition.
#[test]
fn a_non_private_fallback_in_the_confidential_composition_is_refused_in_the_file() {
    let mut value = shipped_json();
    // claude-opus-5 is `anonymized` in the operator's catalog.
    value["compositions"][0]["fallbacks"]["verdict"][1]
        .as_array_mut()
        .unwrap()
        .push("claude-opus-5".into());
    let error = parse_value(&value).unwrap_err();
    assert_eq!(error.code, "code_team_roles_invalid");
    assert_eq!(error.details.unwrap()["model"], "claude-opus-5");
    // The same model is fine where the composition is not confidential.
    let mut value = shipped_json();
    value["compositions"][1]["fallbacks"]["verdict"][1]
        .as_array_mut()
        .unwrap()
        .push("claude-opus-5".into());
    assert!(parse_value(&value).is_ok());
    // A first candidate is held to it as well.
    let mut value = shipped_json();
    value["compositions"][0]["models"]["objection"][0] = "claude-sonnet-5".into();
    assert!(parse_value(&value).is_err());
}

#[test]
fn a_model_the_table_does_not_know_is_left_to_the_live_catalog() {
    // No table entry, a family all the same: the file cannot say it is not
    // private, and every run asks the live catalog.
    let known: Vec<&String> = FAMILY_TABLE
        .as_ref()
        .unwrap()
        .keys()
        .filter(|id| tabled_privacy(id).is_none())
        .filter(|id| !matches!(family_of(id), Some("kimi" | "qwen")))
        .collect();
    let model = known.iter().min().expect("a family model off the table");
    let mut value = shipped_json();
    value["compositions"][0]["fallbacks"]["verdict"][1]
        .as_array_mut()
        .unwrap()
        .push(model.as_str().into());
    assert!(parse_value(&value).is_ok(), "{model}");
}

#[test]
fn a_confidential_seat_passes_over_a_candidate_that_is_served_but_not_private() {
    let roles = Roles::shipped().unwrap();
    let catalog = real_catalog();
    // The first candidates of the check author and of one verdict seat are
    // served, and the operator now declares them anonymized.
    let weakened = declared(&catalog, "grok-4-7", "anonymized");
    let roster = roles
        .roster(CONFIDENTIAL, &BTreeMap::new(), &weakened)
        .unwrap();
    assert_eq!(roster.model_of("check_author"), Some("grok-4-6"));
    assert_eq!(models_of(&roster, "verdict")[1], "grok-4-6");
    assert_eq!(
        roster
            .seats
            .iter()
            .find(|seat| seat.slot == "check_author")
            .and_then(|seat| seat.planned.clone()),
        Some("grok-4-7".to_string())
    );
    // A fallback served but not private is passed over for the next.
    let weakened = declared(&weakened, "grok-4-6", "anonymized");
    let roster = roles
        .roster(CONFIDENTIAL, &BTreeMap::new(), &weakened)
        .unwrap();
    assert_eq!(roster.model_of("check_author"), Some("grok-4-5"));
    // The same operator declaration changes nothing for the other team.
    let power = roles.roster("power", &BTreeMap::new(), &weakened).unwrap();
    assert_eq!(power.model_of("check_author"), Some("openai-gpt-53-codex"));
}

#[test]
fn with_no_private_candidate_a_confidential_seat_is_an_error_that_says_why() {
    let roles = Roles::shipped().unwrap();
    let catalog = real_catalog();
    let builders: Vec<String> = roles
        .composition(CONFIDENTIAL)
        .unwrap()
        .candidates_of("builder")
        .into_iter()
        .cloned()
        .collect();
    // Every candidate served and declared anonymized.
    let mut weakened = catalog.clone();
    for model in &builders {
        weakened = declared(&weakened, model, "anonymized");
    }
    let error = roles
        .roster(CONFIDENTIAL, &BTreeMap::new(), &weakened)
        .unwrap_err();
    assert_eq!(error.code, "code_team_model_unavailable");
    let details = error.details.unwrap();
    assert_eq!(details["role"], "builder");
    assert_eq!(details["reason"], "not_private");
    // The first candidate not served, the others served and not private.
    let weakened = without(&weakened, &["kimi-k3-1-pro"]);
    let error = roles
        .roster(CONFIDENTIAL, &BTreeMap::new(), &weakened)
        .unwrap_err();
    assert_eq!(error.details.unwrap()["reason"], "not_private");
    // None served at all: said as such.
    let gone: Vec<&str> = builders.iter().map(String::as_str).collect();
    let error = roles
        .roster(CONFIDENTIAL, &BTreeMap::new(), &without(&catalog, &gone))
        .unwrap_err();
    assert_eq!(error.details.unwrap()["reason"], "not_served");
    // The model of the other team is not held to it.
    let power = roles
        .roster("power", &BTreeMap::new(), &without(&catalog, &gone))
        .unwrap_err();
    assert_eq!(power.details.unwrap()["reason"], "not_served");
    let mut anonymized = catalog;
    for model in &builders {
        anonymized = declared(&anonymized, model, "anonymized");
    }
    assert!(roles.roster("power", &BTreeMap::new(), &anonymized).is_ok());
}

#[test]
fn a_pin_the_operator_does_not_declare_private_is_refused_in_the_confidential_team() {
    let roles = Roles::shipped().unwrap();
    let catalog = real_catalog();
    let mut pins = BTreeMap::new();
    pins.insert("lead".to_string(), "claude-opus-5".to_string());
    let error = roles.roster(CONFIDENTIAL, &pins, &catalog).unwrap_err();
    assert_eq!(error.code, "code_team_model_unavailable");
    assert_eq!(error.details.unwrap()["reason"], "not_private");
    // Private, it is what the seat runs; and it is no business of the other team.
    pins.insert("lead".to_string(), "kimi-k2-6".to_string());
    assert_eq!(
        roles
            .roster(CONFIDENTIAL, &pins, &catalog)
            .unwrap()
            .model_of("lead"),
        Some("kimi-k2-6")
    );
    pins.insert("lead".to_string(), "claude-opus-5".to_string());
    assert!(roles.roster("power", &pins, &catalog).is_ok());
}

/// Whatever the operator serves and declares, a confidential roster has no seat that is not private.
#[test]
fn a_confidential_roster_never_has_a_seat_that_is_not_private_over_random_declarations() {
    let roles = Roles::shipped().unwrap();
    let every = served_by(&roles, CONFIDENTIAL);
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let (mut oks, mut fell_back) = (0, 0);
    for _ in 0..4000 {
        let catalog = Catalog::new(every.iter().filter_map(|id| match next(10) {
            0 | 1 => None,
            2..=4 => Some((id.clone(), Some("anonymized".to_string()))),
            5 => Some((id.clone(), None)),
            _ => Some((id.clone(), Some("private".to_string()))),
        }));
        if catalog.is_empty() {
            continue;
        }
        match roles.roster(CONFIDENTIAL, &BTreeMap::new(), &catalog) {
            Ok(roster) => {
                oks += 1;
                for seat in &roster.seats {
                    assert!(catalog.is_private(&seat.model), "{}", seat.model);
                    fell_back += usize::from(seat.planned.is_some());
                }
            }
            Err(error) => assert!(
                matches!(
                    error.code.as_str(),
                    "code_team_model_unavailable" | "code_team_family_forbidden"
                ),
                "{error:?}"
            ),
        }
    }
    assert!(oks > 100 && fell_back > 100, "{oks} {fell_back}");
}

#[test]
fn the_declaration_of_privacy_is_e2ee_or_private_and_nothing_else() {
    assert!(declared_private(Some("private")));
    assert!(declared_private(Some("e2ee")));
    for other in [Some("anonymized"), Some("Private"), Some(""), None] {
        assert!(!declared_private(other), "{other:?}");
    }
}

// --- B5: a seat that stands in for another says so ----------------------------------------------

#[test]
fn a_seat_on_a_fallback_names_the_model_it_stands_in_for_and_a_pin_never_does() {
    let roles = Roles::shipped().unwrap();
    let catalog = without(&real_catalog(), &["kimi-k3-1-pro"]);
    let mut pins = BTreeMap::new();
    pins.insert("lead".to_string(), "kimi-k2-6".to_string());
    let roster = roles.roster(CONFIDENTIAL, &pins, &catalog).unwrap();
    let seat = |slot: &str| roster.seats.iter().find(|seat| seat.slot == slot).unwrap();
    assert_eq!(seat("builder").model, "kimi-k3");
    assert_eq!(seat("builder").planned.as_deref(), Some("kimi-k3-1-pro"));
    // A pin is the person's choice: nothing replaced, nothing said.
    assert_eq!(seat("lead").model, "kimi-k2-6");
    assert_eq!(seat("lead").planned, None);
    assert_eq!(seat("check_author").planned, None);
    // The surface reads it by its name.
    let json = serde_json::to_value(&roster).unwrap();
    assert_eq!(json["seats"][1]["planned"], "kimi-k3-1-pro");
    assert!(json["seats"][0].get("planned").is_none());
}

// --- B6: the check author's fallbacks go to a model made for code first --------------------------

#[test]
fn the_power_check_author_falls_back_on_a_model_made_for_code_before_a_generalist() {
    let roles = Roles::shipped().unwrap();
    let found = roles.composition("power").unwrap();
    let mut list: Vec<&str> = vec![found.models["check_author"][0].as_str()];
    list.extend(
        found.fallbacks["check_author"][0]
            .iter()
            .map(String::as_str),
    );
    let privacy = tabled_privacy(list[0]).unwrap();
    let mut generalist_seen = false;
    for model in &list {
        assert_eq!(
            tabled_privacy(model),
            Some(privacy),
            "{model}: equal privacy"
        );
        let for_code = tabled_for_code(model).unwrap();
        generalist_seen |= !for_code;
        assert!(
            !(generalist_seen && for_code),
            "{model} is made for code and comes after a generalist: {list:?}"
        );
    }
    assert!(
        tabled_for_code(list[1]).unwrap(),
        "the first fallback is made for code: {list:?}"
    );
    // Withdrawn, the first candidate gives way to it, not to a generalist.
    let catalog = without(&real_catalog(), &["openai-gpt-53-codex"]);
    let roster = roles.roster("power", &BTreeMap::new(), &catalog).unwrap();
    assert_eq!(roster.model_of("check_author"), Some(list[1]));
    assert_eq!(tabled_for_code(list[1]), Some(true));
}

// --- The audit's tests, kept in the author's suite (audit of 2026-12-04, B1) ---------------------

fn verdict_models(roster: &Roster) -> Vec<String> {
    models_of(roster, "verdict")
}

fn served_catalog(roles: &Roles, composition: &str) -> Vec<String> {
    served_by(roles, composition)
}

/// The last verdict seat has a fallback of its own, and the middle one its own list.
#[test]
fn each_verdict_seat_falls_back_on_its_own_list() {
    let roles = Roles::shipped().unwrap();
    let mut catalog = served_catalog(&roles, "confidential");
    catalog.retain(|m| m != "zai-org-glm-5-2");
    let roster = roles
        .roster("confidential", &BTreeMap::new(), &served(&catalog))
        .unwrap();
    assert_eq!(
        verdict_models(&roster),
        vec!["deepseek-v4-pro", "grok-4-7", "z-ai-glm-5-3"]
    );
    assert_eq!(roster.model_of("lead"), Some("z-ai-glm-5-3"));
    catalog.retain(|m| m != "grok-4-7" && m != "grok-4-6");
    let roster = roles
        .roster("confidential", &BTreeMap::new(), &served(&catalog))
        .unwrap();
    assert_eq!(
        verdict_models(&roster),
        vec!["deepseek-v4-pro", "grok-4-5", "z-ai-glm-5-3"]
    );
    assert_eq!(roster.model_of("check_author"), Some("grok-4-5"));
    catalog.retain(|m| m != "deepseek-v4-pro");
    let roster = roles
        .roster("confidential", &BTreeMap::new(), &served(&catalog))
        .unwrap();
    assert_eq!(verdict_models(&roster)[0], "deepseek-v4-pro-0813");
    assert_eq!(roster.model_of("objection"), Some("deepseek-v4-pro-0813"));
}

/// A pin on ONE of the three verdict seats, in the builder's family, keeps the builder's fallbacks out of that family.
#[test]
fn a_pin_on_one_verdict_seat_keeps_the_builder_fallback_out_of_its_family() {
    let roles = Roles::shipped().unwrap();
    let mut catalog = served_catalog(&roles, "confidential");
    catalog.retain(|m| m != "kimi-k3-1-pro");
    catalog.push("e2ee-kimi-k3-p".into());
    let mut pins = BTreeMap::new();
    pins.insert("verdict_2".to_string(), "kimi-k3".to_string());
    let roster = roles
        .roster("confidential", &pins, &served(&catalog))
        .unwrap();
    assert_eq!(
        roster.model_of("builder"),
        Some("qwen3-coder-480b-a35b-instruct-turbo")
    );
    assert_eq!(verdict_models(&roster)[1], "kimi-k3");
}

/// A list of fallbacks with MORE entries than the role has seats is refused too.
#[test]
fn a_fallback_list_with_too_many_entries_is_refused() {
    let mut value = shipped_json();
    value["compositions"][0]["fallbacks"]["lead"]
        .as_array_mut()
        .unwrap()
        .push(serde_json::json!(["z-ai-glm-5-3"]));
    assert!(parse_value(&value).is_err());
}

/// Two fallbacks that share a family are refused in the file, though no first candidate of either does.
#[test]
fn a_clash_between_two_fallbacks_only_is_refused_in_the_file() {
    let mut value = shipped_json();
    value["compositions"][0]["fallbacks"]["check_author"][0]
        .as_array_mut()
        .unwrap()
        .push("qwen-4-max".into());
    assert_eq!(
        parse_value(&value).unwrap_err().code,
        "code_team_family_forbidden"
    );
}

/// A served first candidate is never moved by a pin of a dependent role.
#[test]
fn a_served_first_candidate_is_never_moved_by_a_pin_of_a_dependent_role() {
    let roles = Roles::shipped().unwrap();
    let catalog = served_catalog(&roles, "confidential");
    let mut pins = BTreeMap::new();
    pins.insert("verdict_1".to_string(), "kimi-k3".to_string());
    let error = roles
        .roster("confidential", &pins, &served(&catalog))
        .unwrap_err();
    assert_eq!(error.code, "code_team_family_forbidden");
}
