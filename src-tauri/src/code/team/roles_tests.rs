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
            .roster(&composition.id, &BTreeMap::new(), &ids)
            .unwrap();
        assert_eq!(roster.seats.len(), 7, "{}", composition.id);
    }
}

#[test]
fn each_composition_keeps_the_family_constraints_and_reports_reuse() {
    let roles = Roles::shipped().unwrap();
    for id in ["confidential", "power"] {
        let roster = roles.roster(id, &BTreeMap::new(), &[]).unwrap();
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
    let roster = roles.roster("confidential", &BTreeMap::new(), &[]).unwrap();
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
    let catalog = vec!["zai-org-glm-5-2".to_string()];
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
        roles.roster("confidential", &pins, &[]).is_err(),
        "verdict has three seats, verdict_1..3"
    );
    assert_eq!(parse_slot("verdict_3"), Some(("verdict", 2)));
    assert_eq!(parse_slot("verdict_0"), None);
    assert_eq!(parse_slot("verdict_10"), None);
    let mut pins = BTreeMap::new();
    pins.insert("lead_1".to_string(), "zai-org-glm-5-2".to_string());
    assert!(
        roles.roster("confidential", &pins, &[]).is_err(),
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
        let error = roles.roster("power", &pins, &[]).unwrap_err();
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
            roles.roster("power", &pins, &[]).unwrap_err().code,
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
