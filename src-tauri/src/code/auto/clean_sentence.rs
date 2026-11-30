//! The clean verdict in a sentence, translated (passes 6 to 9).
//! A part of [`super`] (`clean.rs`), apart for its size.

use super::*;

/// At most five tests of a list, and how many more (pass 8).
fn base_red_list(tests: &[String]) -> String {
    let shown = tests.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
    if tests.len() > 5 {
        crate::tr!(
            "{shown} and {more} more",
            shown = shown,
            more = tests.len() - 5
        )
    } else {
        shown
    }
}

impl Verdict {
    /// The verdict in a sentence, translated (pass 6, P4): types not
    /// verified are said whatever `passed` is, and "the project's tests
    /// pass" never stands alone beside them; a type check that ran is never
    /// "no test".
    #[must_use]
    pub fn sentence(&self) -> String {
        let files = self.types_not_verified.as_ref().map(|types| {
            types
                .files
                .iter()
                .map(|one| {
                    let reason = match one.reason {
                        NotVerifiedReason::Encoding => crate::tr!("encoding not admitted"),
                        NotVerifiedReason::Directive => crate::tr!(
                            "a type checker's directive present in this file (before or by the run)"
                        ),
                        NotVerifiedReason::Stub => {
                            crate::tr!("a type stub the run added or changed")
                        }
                    };
                    format!("{} ({reason})", one.file)
                })
                .collect::<Vec<_>>()
                .join(", ")
        });
        if let Some(why) = &self.unverifiable {
            // Never shown as a green, and the types not verified said too
            // (pass 7).
            return match files {
                Some(files) => crate::tr!(
                    "Clean verdict: not verifiable ({why}), and its types are not verified: {files}.",
                    why = why,
                    files = files
                ),
                None => crate::tr!("Clean verdict: not verifiable ({why}).", why = why),
            };
        }
        if !self.shape_changed.is_empty() {
            return crate::tr!(
                "Clean verdict: the project's tests fail: the run changes the shape of files of the base: {paths}.",
                paths = self.shape_changed.join(", ")
            );
        }
        if !self.unjudged.is_empty() {
            // Pass 9: what the verdict did not read back as it is on the
            // disk is a red, named.
            return crate::tr!(
                "Clean verdict: the project's tests fail: the verdict could not judge {paths} as it is on the disk.",
                paths = self.unjudged.join(", ")
            );
        }
        if self.passed.is_none() && !(self.base_red.is_empty() && self.base_red_types.is_empty()) {
            // Passes 8 and 9: neither a green nor a red, never "tests
            // pass", with the runner's reserve as the green says it.
            let mut parts = vec![crate::tr!(
                "every test that passed at the start still passes"
            )];
            if !self.base_red.is_empty() {
                parts.push(crate::tr!(
                    "{count} already red at the start still fail: {tests}",
                    count = self.base_red.len(),
                    tests = base_red_list(&self.base_red)
                ));
            }
            if !self.base_red_types.is_empty() {
                parts.push(crate::tr!(
                    "its types were already red at the start: {count} errors, none new",
                    count = self.base_red_types.len()
                ));
            }
            let mut said = crate::tr!(
                "Clean verdict: red at the start: {what}. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here.",
                what = parts.join("; ")
            );
            if let Some(files) = files {
                said.push(' ');
                said.push_str(&crate::tr!(
                    "Its types are not verified: {files}.",
                    files = files
                ));
            }
            return said;
        }
        let Some(files) = files else {
            return match self.passed {
                Some(true) => crate::tr!("Clean verdict: the project's tests pass. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here."),
                Some(false) => crate::tr!("Clean verdict: the project's tests fail."),
                None => crate::tr!("Clean verdict: the project declares no test Sub Rosa runs."),
            };
        };
        match self.passed {
            Some(true) => crate::tr!("Clean verdict: the project's tests pass, and its types are not verified: {files}. The code under test runs inside the test runner: code that rewrites the runner's own report is not caught here.", files = files),
            Some(false) => crate::tr!("Clean verdict: the project's tests fail, and its types are not verified: {files}.", files = files),
            None => crate::tr!("Clean verdict: the project's types are not verified: {files}.", files = files),
        }
    }
}
