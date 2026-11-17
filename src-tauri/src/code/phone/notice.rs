//! The two notifications a supervised run may send to the phone (lot C6.3):
//! **waiting for your answer** (an approval or an intent waits on the
//! person) and **ready to review** (a turn that worked ended, or the run
//! did). Nothing else notifies.
//!
//! There is no push service. A notification can only come from a pass of
//! the synchronisation that ran on the phone: the app in front, the app
//! woken on resume, or a background refresh iOS grants when it chooses
//! (`ios_background`). The pass compares the mirrors it held before with
//! the mirrors it holds after, so a phase seen by an earlier pass (or an
//! earlier launch) is never announced twice, and no state is kept for it.
//!
//! What a notification says of a run is its title and nothing more: no
//! command, no file, no cost.

use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

/// What the phone is told.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// An approval or an intent waits on the person.
    Waiting,
    /// A turn that worked ended, or the run ended.
    Ready,
}

/// A mirror as a pass found it: the run, its device, its phase, its title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Seen {
    pub run_id: String,
    pub device_id: Option<String>,
    pub phase: String,
    pub title: String,
}

/// One notification: of which run, of what kind, and the run's title.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Notice {
    pub run_id: String,
    pub kind: Kind,
    pub title: String,
}

/// The mirrors this device holds, as a pass compares them. Empty when they
/// cannot be read: nothing is announced then.
pub async fn snapshot(pool: &SqlitePool) -> Vec<Seen> {
    query("SELECT run_id, device_id, phase, title FROM code_run_mirrors ORDER BY updated_at DESC LIMIT 200")
        .fetch_all(pool)
        .await
        .map(|rows| {
            rows.iter()
                .filter_map(|row| {
                    Some(Seen {
                        run_id: row.try_get("run_id").ok()?,
                        device_id: row.try_get("device_id").ok()?,
                        phase: row.try_get("phase").ok()?,
                        title: row.try_get("title").ok()?,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What moved between two snapshots of one pass, for the runs another
/// device runs (`me` is this device): a phase that became `waiting`, and a
/// `working` phase that became `idle` or `ended`. A run first seen by this
/// pass is announced only when it waits: one that is already over is
/// history, not news.
#[must_use]
pub fn transitions(before: &[Seen], after: &[Seen], me: Option<&str>) -> Vec<Notice> {
    after
        .iter()
        .filter(|seen| seen.device_id.is_some() && seen.device_id.as_deref() != me)
        .filter_map(|seen| {
            let earlier = before
                .iter()
                .find(|b| b.run_id == seen.run_id)
                .map(|b| b.phase.as_str());
            let kind = match (earlier, seen.phase.as_str()) {
                (Some("waiting"), "waiting") => return None,
                (_, "waiting") => Kind::Waiting,
                (Some("working"), "idle" | "ended") => Kind::Ready,
                _ => return None,
            };
            Some(Notice {
                run_id: seen.run_id.clone(),
                kind,
                title: seen.title.clone(),
            })
        })
        .collect()
}

/// The title and the body of a notice: the run's title (or a word for a
/// run without one), and one fixed phrase. Nothing else of the run.
#[must_use]
pub fn text(notice: &Notice) -> (String, String) {
    let title = notice.title.trim();
    let title = if title.is_empty() {
        crate::tr!("A code run")
    } else {
        title
            .chars()
            .take(crate::code::mirror::MAX_TITLE_CHARS)
            .collect()
    };
    let body = match notice.kind {
        Kind::Waiting => crate::tr!("Waiting for your answer."),
        Kind::Ready => crate::tr!("Ready to review."),
    };
    (title, body)
}

/// Posts the notices of one pass on the phone, each opening its run.
/// Best effort: a refused permission is not an error.
#[cfg(mobile)]
pub fn announce(app: &tauri::AppHandle, notices: &[Notice]) {
    use tauri_plugin_notification::NotificationExt;
    for notice in notices {
        let (title, body) = text(notice);
        let _ = app
            .notification()
            .builder()
            .title(title)
            .body(body)
            .extra(
                crate::destinations::EXTRA_KEY,
                crate::destinations::code_run(&notice.run_id),
            )
            .show();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seen(run: &str, device: &str, phase: &str) -> Seen {
        Seen {
            run_id: run.into(),
            device_id: Some(device.into()),
            phase: phase.into(),
            title: format!("Title of {run}"),
        }
    }

    #[test]
    fn only_waiting_and_ready_are_announced() {
        let before = vec![
            seen("a", "mac", "working"),
            seen("b", "mac", "working"),
            seen("c", "mac", "idle"),
            seen("d", "mac", "waiting"),
            seen("e", "mac", "working"),
        ];
        let after = vec![
            seen("a", "mac", "waiting"),
            seen("b", "mac", "idle"),
            seen("c", "mac", "working"),
            seen("d", "mac", "waiting"),
            seen("e", "mac", "ended"),
            seen("f", "mac", "waiting"),
            seen("g", "mac", "idle"),
        ];
        let got: Vec<(String, Kind)> = transitions(&before, &after, Some("phone"))
            .into_iter()
            .map(|n| (n.run_id, n.kind))
            .collect();
        assert_eq!(
            got,
            vec![
                ("a".into(), Kind::Waiting),
                ("b".into(), Kind::Ready),
                ("e".into(), Kind::Ready),
                ("f".into(), Kind::Waiting),
            ]
        );
    }

    #[test]
    fn this_devices_own_runs_are_never_announced() {
        let before = vec![seen("a", "phone", "working")];
        let after = vec![seen("a", "phone", "waiting")];
        assert!(transitions(&before, &after, Some("phone")).is_empty());
        let mut orphan = seen("b", "mac", "waiting");
        orphan.device_id = None;
        assert!(transitions(&[], &[orphan], Some("phone")).is_empty());
    }

    #[test]
    fn a_notice_says_the_title_and_nothing_else_of_the_run() {
        let mut notice = Notice {
            run_id: "run_1".into(),
            kind: Kind::Waiting,
            title: "Fix the login form".into(),
        };
        let (title, body) = text(&notice);
        assert_eq!(title, "Fix the login form");
        assert_eq!(body, "Waiting for your answer.");
        notice.kind = Kind::Ready;
        assert_eq!(text(&notice).1, "Ready to review.");
        notice.title = "  ".into();
        assert_eq!(text(&notice).0, "A code run");
        // The body is one of two fixed phrases, whatever the run holds.
        for kind in [Kind::Waiting, Kind::Ready] {
            notice.kind = kind;
            notice.title = "rm -rf build && cdm_secret".into();
            let (_, body) = text(&notice);
            assert!(["Waiting for your answer.", "Ready to review."].contains(&body.as_str()));
        }
    }
}
