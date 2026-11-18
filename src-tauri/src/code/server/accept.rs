//! `subrosa-code approvals keys|accept` (lot C6.4): the acceptance of a
//! phone's approval key on a machine without a screen of Sub Rosa's.
//!
//! The rule of C6.2 (pass 2) holds as it is: a received key row is a
//! transport, and a key signs nothing here until the person accepted it
//! HERE, where an adversary of the synchronisation cannot write
//! (`code_approval_key_trust`, never synchronised, written only by
//! [`crate::code::approvals::desk::accept`]). On a server the gesture is a
//! terminal of the machine, and the comparison is made harder to skip than
//! on a screen: the machine shows the key's fingerprint with four of its
//! eight groups hidden, at places drawn now, and the person types those
//! four as the phone shows them. A key whose fingerprint differs anywhere
//! in those groups is refused, nothing is written; the 128 bits of the
//! fingerprint leave no other key to be made to match them all.
//!
//! The answer is read from the terminal only (standard input must be one):
//! a pipe, a file or a synchronised row never accepts a key.

use std::io::{BufRead as _, Write as _};

use crate::code::approvals::{self, desk};

/// How many groups the person types (of eight).
pub const TYPED_GROUPS: usize = 4;
/// The groups of a fingerprint.
const GROUPS: usize = 8;

/// Four distinct places among the eight, drawn now, in order.
#[must_use]
pub fn draw_places() -> Vec<usize> {
    use rand::seq::index::sample;
    let mut places = sample(&mut rand::rng(), GROUPS, TYPED_GROUPS).into_vec();
    places.sort_unstable();
    places
}

/// The fingerprint as the machine shows it: the drawn places hidden.
#[must_use]
pub fn masked(fingerprint: &str, places: &[usize]) -> String {
    fingerprint
        .split('-')
        .enumerate()
        .map(|(i, group)| {
            if places.contains(&i) {
                "····".to_string()
            } else {
                group.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join("-")
}

/// Whether `typed` (the hidden groups as the person read them on the
/// phone, in order, separated or not by blanks or dashes, in any case)
/// is exactly the groups of `fingerprint` at `places`. Fewer than
/// [`TYPED_GROUPS`] places, or a fingerprint that is not eight groups of
/// four hex digits, never matches.
#[must_use]
pub fn groups_match(fingerprint: &str, places: &[usize], typed: &str) -> bool {
    let groups: Vec<&str> = fingerprint.split('-').collect();
    if groups.len() != GROUPS
        || !groups
            .iter()
            .all(|g| g.len() == 4 && g.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return false;
    }
    let mut distinct = places.to_vec();
    distinct.sort_unstable();
    distinct.dedup();
    if distinct.len() < TYPED_GROUPS || distinct.len() != places.len() {
        return false;
    }
    if places.iter().any(|&p| p >= GROUPS) {
        return false;
    }
    let expected: String = places
        .iter()
        .map(|&p| groups[p].to_ascii_uppercase())
        .collect();
    let given: String = typed
        .chars()
        .filter(|c| !matches!(c, ' ' | '-' | '\t'))
        .collect::<String>()
        .to_ascii_uppercase();
    !given.is_empty() && given == expected
}

/// Whether standard input is a terminal.
fn stdin_is_terminal() -> bool {
    // SAFETY: isatty(3) reads a descriptor's kind and touches no memory.
    #[allow(unsafe_code)]
    unsafe {
        libc::isatty(0) == 1
    }
}

/// `approvals keys`: the keys this machine knows, one JSON line each.
pub async fn keys(pool: &sqlx_sqlite::SqlitePool) -> Result<(), String> {
    let listed = approvals::list_keys(pool)
        .await
        .map_err(|error| error.message)?;
    let mut out = std::io::stdout().lock();
    for key in listed {
        let line = serde_json::json!({
            "id": key.id,
            "device_id": key.device_id,
            "device_name": key.device_name,
            "declared_protection": key.declared_protection,
            "created_at": key.created_at,
            "revoked": key.revoked_at.is_some(),
            "accepted_here": key.accepted_here,
        });
        let _ = writeln!(out, "{line}");
    }
    Ok(())
}

/// `approvals accept <key_id>`: shows the key with four groups hidden, asks
/// for them as the phone shows them, and accepts it through the desk's own
/// `accept` when they match.
pub async fn accept(pool: &sqlx_sqlite::SqlitePool, key_id: &str) -> Result<(), String> {
    if !stdin_is_terminal() {
        return Err("Accepting a key is typed at this machine's terminal: run it in a terminal, not from a pipe or a script.".into());
    }
    let listed = approvals::list_keys(pool)
        .await
        .map_err(|error| error.message)?;
    let key = listed
        .iter()
        .find(|key| key.id == key_id)
        .ok_or("No approval key has this id here. `subrosa-code approvals keys` lists them.")?;
    if key.revoked_at.is_some() {
        return Err("This key was revoked. Set up approvals on the phone again.".into());
    }
    let places = draw_places();
    let shown: Vec<String> = places.iter().map(|p| (p + 1).to_string()).collect();
    eprintln!(
        "Key {} of the device {} ({}), named {:?}.",
        key.id, key.device_id, key.declared_protection, key.device_name
    );
    eprintln!("Fingerprint here: {}", masked(&key.fingerprint, &places));
    eprint!(
        "Type groups {} as your phone shows them: ",
        shown.join(", ")
    );
    let _ = std::io::stderr().flush();
    let mut line = String::new();
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(|error| format!("Nothing was read: {error}"))?;
    if !groups_match(&key.fingerprint, &places, line.trim()) {
        return Err("These groups are not this key's. Nothing was accepted: compare the fingerprint on both devices and try again.".into());
    }
    desk::accept(pool, key_id, &key.fingerprint, chrono::Utc::now())
        .await
        .map_err(|error| error.message)?;
    eprintln!("Accepted: this phone may now answer the approvals of this machine's runs.");
    Ok(())
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    const PRINT: &str = "A1B2-C3D4-E5F6-0718-293A-4B5C-6D7E-8F90";

    #[test]
    fn the_hidden_groups_must_be_typed_exactly() {
        let places = [1, 3, 4, 7];
        assert!(groups_match(PRINT, &places, "c3d4 0718 293a 8f90"));
        assert!(groups_match(PRINT, &places, "C3D4-0718-293A-8F90"));
        assert!(groups_match(PRINT, &places, "C3D40718293A8F90"));
        // One digit off, a group out of order, one missing, one too many.
        assert!(!groups_match(PRINT, &places, "C3D4 0718 293A 8F91"));
        assert!(!groups_match(PRINT, &places, "0718 C3D4 293A 8F90"));
        assert!(!groups_match(PRINT, &places, "C3D4 0718 293A"));
        assert!(!groups_match(PRINT, &places, "C3D4 0718 293A 8F90 A1B2"));
        // The groups shown on this machine are not the answer.
        assert!(!groups_match(PRINT, &places, "A1B2 E5F6 4B5C 6D7E"));
        assert!(!groups_match(PRINT, &places, ""));
    }

    #[test]
    fn fewer_than_four_places_or_a_strange_fingerprint_never_match() {
        assert!(!groups_match(PRINT, &[1, 3, 4], "C3D4 0718 293A"));
        assert!(!groups_match(PRINT, &[1, 1, 3, 4], "C3D4 C3D4 0718 293A"));
        assert!(!groups_match(PRINT, &[1, 3, 4, 8], "C3D4 0718 293A 0000"));
        assert!(!groups_match("A1B2-C3D4", &[0, 1], "A1B2 C3D4"));
        assert!(!groups_match(
            "ZZZZ-C3D4-E5F6-0718-293A-4B5C-6D7E-8F90",
            &[0, 1, 2, 3],
            "ZZZZ C3D4 E5F6 0718"
        ));
    }

    #[tokio::test]
    async fn a_key_is_never_accepted_from_a_pipe() {
        // The tests run with stdin from /dev/null or a pipe: no terminal.
        assert!(!stdin_is_terminal());
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .unwrap();
        crate::db::migrations::run_migrations(&pool).await.unwrap();
        let refused = accept(&pool, "any-key").await.unwrap_err();
        assert!(refused.contains("terminal"), "{refused}");
    }

    #[test]
    fn the_machine_hides_what_the_person_types() {
        let places = draw_places();
        assert_eq!(places.len(), TYPED_GROUPS);
        let shown = masked(PRINT, &places);
        let groups: Vec<&str> = PRINT.split('-').collect();
        for (i, group) in groups.iter().enumerate() {
            assert_eq!(shown.contains(group), !places.contains(&i), "{shown}");
        }
    }
}
