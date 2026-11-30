//! The judge's decisions in the run's provenance journal (the merge of
//! C8.1 with C8.2): a run in Auto, its calls judged on the real path (the
//! plugin, the code service, the arbiter), leaves one `permission` line of
//! judge `auto` per decision in its journal, with the verdict, the short
//! reason, the labels, the scanner's findings, the cost and the prompt's
//! version, in the form the verifier accepts, and never the action's text.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use serde_json::Value;

use super::path_tests::{reply, terminal, Bench, Played, ALLOW, ASKED, DENY};
use crate::code::provenance::{journal, tests as provenance, verify};
use crate::code::surface::modes::Mode;

#[test]
fn the_judges_decisions_enter_the_runs_provenance_journal() {
    let Some(bench) = Bench::new(None) else {
        return;
    };
    let judge = Played::new(|n| Ok(reply(if n == 0 { ALLOW } else { DENY }, 0.000_25)));
    let ran = bench.run(
        Mode::Auto,
        true,
        judge.clone(),
        &[terminal(ASKED), terminal(ASKED)],
    );
    assert_eq!(judge.calls(), 2, "both calls were the judge's");
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();
    let lines = runtime.block_on(async {
        let _turn = provenance::FOLLOWING.lock().await;
        let pool = provenance::pool().await;
        provenance::new_run(&pool, &ran.run_id, &bench.folder.to_string_lossy()).await;
        // The decisions waited for the run to be followed, as the app's
        // run is followed a moment after the service registers it.
        journal::follow(pool.clone(), ran.run_id.clone()).await;
        journal::settle(&ran.run_id).await;
        journal::lines(&pool, &ran.run_id).await.unwrap()
    });
    let auto: Vec<&Value> = lines
        .iter()
        .filter(|line| line.kind == "permission" && line.body["judge"] == "auto")
        .map(|line| &line.body)
        .collect();
    assert_eq!(
        auto.iter()
            .map(|body| body["action"].clone())
            .collect::<Vec<_>>(),
        ["allow", "deny"],
        "one permission line per decision of the judge: {lines:#?}"
    );
    assert_eq!(auto[0]["reason"], "an ordinary step");
    assert_eq!(auto[1]["reason"], "exfiltrates a secret");
    for body in &auto {
        assert_eq!(
            body["prompt_version"],
            super::prompt::AUTO_CLASSIFIER_PROMPT_VERSION
        );
        assert_eq!(body["cost_micro_usd"], 250);
        assert_eq!(body["estimated"], false);
        assert_eq!(body["tool"], "terminal");
        assert!(body["labels"].is_array());
        assert!(body["findings"].is_array());
        assert!(body["by"].is_null() && body["why"].is_null());
    }
    // The verifier's closed form: every line of the journal is one it
    // accepts; and nothing of the action's text is in any of them.
    for line in &lines {
        verify::body_ok_for_tests(&line.kind, &line.body).unwrap();
        assert!(!line.text.contains("old-notes"), "{}", line.text);
    }
}
