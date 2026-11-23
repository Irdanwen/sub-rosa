//! The note of a commit made from the app's git panel (lot C8.2,
//! finishing, D2): written beside the commit, never in its way.
//!
//! The commit is made, then its note is written by a task of its own. A
//! seal waits up to `journal::FOLLOWED_PATIENCE` for another process that
//! follows the run (a run of the code CLI) before it refuses: the button
//! never waits for that. What came of the note, while it is written and
//! when it was not, is kept for the chat until the next commit, and the
//! run bar says it, so a commit without a note is never silent.
//!
//! Kept in this process only, on purpose: it says why the last commit of
//! this launch has no note. A relaunch reads the journal as it stands
//! (its last checkpoint), and `subrosa-code provenance attach` writes a
//! missing note later.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;

/// What came of a chat's last commit's note.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CommitNote {
    /// The commit, escaped as the run bar shows any text.
    pub commit: String,
    /// `writing` while the task runs, `refused` when the note was not
    /// written. A note written leaves nothing here: the journal says it.
    pub state: &'static str,
    /// Why it was not written: the seal's or the export's code.
    pub code: Option<String>,
}

/// The run bar is told to read the run's provenance again.
pub const PROVENANCE_EVENT: &str = "subrosa://code-provenance";

static NOTES: std::sync::LazyLock<Mutex<HashMap<String, CommitNote>>> =
    std::sync::LazyLock::new(Mutex::default);

fn notes() -> std::sync::MutexGuard<'static, HashMap<String, CommitNote>> {
    NOTES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// What came of `session_id`'s last commit's note, if it is not written.
#[must_use]
pub fn note_of(session_id: &str) -> Option<CommitNote> {
    notes().get(session_id).cloned()
}

/// Writes `commit`'s note by `work`, on a task of its own: returns at
/// once, the note said `writing` until `work` ends; then forgotten when it
/// was written, said `refused` with its code when not, and `done` called
/// (the run bar told). A later commit of the chat replaces what an earlier
/// one left, and the earlier task, ending after, never writes over it.
pub fn write_in_background<W, D>(session_id: &str, commit: &str, work: W, done: D)
where
    W: std::future::Future<Output = Result<(), String>> + Send + 'static,
    D: FnOnce() + Send + 'static,
{
    let shown = super::format::shown(commit);
    notes().insert(
        session_id.to_string(),
        CommitNote {
            commit: shown.clone(),
            state: "writing",
            code: None,
        },
    );
    let session = session_id.to_string();
    tauri::async_runtime::spawn(async move {
        let outcome = work.await;
        {
            let mut notes = notes();
            // Only this commit's entry: a later commit's stays.
            if notes.get(&session).is_some_and(|note| note.commit == shown) {
                match outcome {
                    Ok(()) => {
                        notes.remove(&session);
                    }
                    Err(code) => {
                        notes.insert(
                            session.clone(),
                            CommitNote {
                                commit: shown,
                                state: "refused",
                                code: Some(code),
                            },
                        );
                    }
                }
            }
        }
        done();
    });
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// D2: the commit's path never waits for its note: the call returns at
    /// once while the note is written; a refusal is kept with its code and
    /// the bar told; a note written leaves nothing.
    #[tokio::test]
    async fn a_commit_s_note_is_written_beside_it_and_a_refusal_is_said() {
        let (told, heard) = tokio::sync::oneshot::channel();
        let since = std::time::Instant::now();
        write_in_background(
            "s-refused",
            "c0ffee",
            async {
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
                Err(crate::code::provenance::journal::FOLLOWED_CODE.to_string())
            },
            move || {
                let _ = told.send(());
            },
        );
        assert!(
            since.elapsed() < std::time::Duration::from_millis(500),
            "the commit waited for its note: {:?}",
            since.elapsed()
        );
        assert_eq!(note_of("s-refused").unwrap().state, "writing");
        tokio::time::timeout(std::time::Duration::from_secs(10), heard)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(
            note_of("s-refused"),
            Some(CommitNote {
                commit: "c0ffee".into(),
                state: "refused",
                code: Some(crate::code::provenance::journal::FOLLOWED_CODE.into()),
            })
        );
        let (told, heard) = tokio::sync::oneshot::channel();
        write_in_background("s-written", "beef", async { Ok(()) }, move || {
            let _ = told.send(());
        });
        heard.await.unwrap();
        assert_eq!(note_of("s-written"), None);
    }

    /// D2: an earlier commit's task that ends after a later commit never
    /// writes over what the later one says.
    #[tokio::test]
    async fn an_earlier_commit_s_note_never_writes_over_a_later_one() {
        let (told, heard) = tokio::sync::oneshot::channel();
        write_in_background(
            "s-two",
            "first",
            async {
                tokio::time::sleep(std::time::Duration::from_millis(300)).await;
                Err("late".to_string())
            },
            move || {
                let _ = told.send(());
            },
        );
        write_in_background(
            "s-two",
            "second",
            std::future::pending::<Result<(), String>>(),
            || {},
        );
        heard.await.unwrap();
        let note = note_of("s-two").unwrap();
        assert_eq!((note.commit.as_str(), note.state), ("second", "writing"));
    }
}
