//! Run mirrors in the registry (lot C6.1, ADR-0130).
//!
//! `code_run_mirrors` rides the generic row codec; what is particular to it
//! lives here so the sync engine only names it.
//!
//! * **A version gate.** Mirrors leave once every native app of the account
//!   announces a version that reads them (`MIRRORS_SINCE`), the gate of
//!   ADR-0110 section 5 that the compact file format already uses. An older
//!   app would set every revision aside as an issue, one per step of every
//!   run; until it updates nothing leaves, and when the gate opens each
//!   mirror leaves once, as it stands.
//! * **A deletion leaves only for what the service may hold.** A mirror
//!   deleted before any of its revisions was sealed takes its unsent rows
//!   with it and leaves no tombstone.
//! * **A received row is checked** by `code::mirror::admit_row`, with this
//!   device's id: a mirror that names the receiving device as its runner is
//!   refused.

use super::*;
use serde_json::Map;

/// The first version that reads run mirrors. A release cut before C6.1
/// merges must not carry this version, or the gate would open too early.
pub(super) const MIRRORS_SINCE: (u64, u64, u64) = (1, 98, 0);

/// The trigger condition that holds mirrors back until every app reads
/// them.
pub(super) fn mirrors_ready() -> String {
    " AND (SELECT mirrors_ready FROM account_storage_state WHERE id=1)=1".to_string()
}

/// Whether the service may hold a revision of `object`: this device holds a
/// head for it, or sealed one (sealed is the moment it may have left).
pub(super) fn known_to_service(object: &str) -> String {
    format!("(EXISTS(SELECT 1 FROM account_sync_heads WHERE object_id={object}) OR EXISTS(SELECT 1 FROM account_sync_outbox WHERE object_id={object} AND ciphertext IS NOT NULL))")
}

/// A mirror deleted before the service could hold it takes its unsent rows
/// with it, so nothing about it ever leaves (audit of C6.1, B7).
pub(super) fn forget_trigger() -> (String, String) {
    let name = "account_sync_code_run_mirrors_forget".to_string();
    let sql = format!(
        "CREATE TRIGGER {name} AFTER DELETE ON code_run_mirrors WHEN (SELECT account_id IS NOT NULL AND applying=0 FROM account_sync_control WHERE id=1) AND NOT {} BEGIN DELETE FROM account_sync_outbox WHERE object_id=OLD.id AND ciphertext IS NULL; END",
        known_to_service("OLD.id")
    );
    (name, sql)
}

/// Checks a received mirror against the closed list, with this device's id.
pub(super) async fn admit(
    conn: &mut sqlx_sqlite::SqliteConnection,
    object: &str,
    row: &Map<String, Value>,
) -> Result<(), AppError> {
    let me: Option<String> = query("SELECT device_id FROM account_sync_control WHERE id=1")
        .fetch_optional(&mut *conn)
        .await?
        .and_then(|r| r.get("device_id"));
    crate::code::mirror::admit_row(object, row, me.as_deref())
}

/// Checks a received row of an approval (lot C6.2) against its closed
/// list, with this device's id: no request, decision or key may name the
/// receiving device as its writer.
pub(super) async fn admit_approval(
    conn: &mut sqlx_sqlite::SqliteConnection,
    table: &str,
    object: &str,
    row: &Map<String, Value>,
) -> Result<(), AppError> {
    let me: Option<String> = query("SELECT device_id FROM account_sync_control WHERE id=1")
        .fetch_optional(&mut *conn)
        .await?
        .and_then(|r| r.get("device_id"));
    match table {
        "code_approval_requests" => {
            crate::code::approvals::admit_request(object, row, me.as_deref())
        }
        "code_approval_decisions" => {
            crate::code::approvals::admit_decision(object, row, me.as_deref())
        }
        "code_approval_keys" => {
            crate::code::approvals::admit_key(object, row, me.as_deref())?;
            // A revocation is monotone (pass 2 of C6.2): a key this device
            // ever saw revoked never comes back alive, whatever a peer
            // writes; the row that tries is set aside.
            let revoked_here: bool = query(
                "SELECT 1 FROM code_approval_key_trust WHERE key_id=? AND revoked_at IS NOT NULL",
            )
            .bind(object)
            .fetch_optional(&mut *conn)
            .await?
            .is_some();
            if revoked_here && row.get("revoked_at").is_none_or(Value::is_null) {
                return Err(error("sync_format_invalid"));
            }
            Ok(())
        }
        _ => Err(error("sync_format_invalid")),
    }
}

/// The native apps that hold mirrors back: not revoked, announcing no
/// version or one before [`MIRRORS_SINCE`]. A browser reads no mirror and is
/// left out.
pub(super) fn mirror_blockers(devices: &[Value]) -> Vec<String> {
    super::storage::blockers_before(devices, MIRRORS_SINCE)
}

/// Records whether every app reads mirrors. When the gate opens, the
/// mirrors of the runs this device holds leave once, as they stand: what
/// changed while it was closed queued nothing.
pub(super) async fn set_gate(pool: &SqlitePool, open: bool) -> Result<(), AppError> {
    let mut tx = pool.begin().await?;
    let was: i64 = query("SELECT mirrors_ready FROM account_storage_state WHERE id=1")
        .fetch_optional(&mut *tx)
        .await?
        .map_or(0, |r| r.get("mirrors_ready"));
    query("UPDATE account_storage_state SET mirrors_ready=? WHERE id=1")
        .bind(open)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    if open && was == 0 {
        super::sync::enqueue_own_mirrors(pool).await?;
    }
    Ok(())
}

/// The last release that does not read run mirrors: 1.97.4, the last of
/// the hotfixes (1.97.2 to 1.97.4) published from main after this lot
/// branched from 1.97.1.
#[cfg(test)]
const LAST_RELEASE_WITHOUT_MIRRORS: (u64, u64, u64) = (1, 97, 4);

#[cfg(test)]
mod tests {
    use super::*;

    fn version(text: &str) -> (u64, u64, u64) {
        let mut parts = text.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
        (
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
            parts.next().unwrap_or(0),
        )
    }

    /// The gate names the first release that reads mirrors. A release that
    /// carries this code under a lower number would keep the gate shut
    /// until a later one; this fails as soon as the package is bumped for
    /// such a release, so the constant moves with it (one constant, here).
    #[test]
    fn the_version_gate_is_the_release_that_carries_the_mirrors() {
        assert!(MIRRORS_SINCE > LAST_RELEASE_WITHOUT_MIRRORS);
        let package = version(env!("CARGO_PKG_VERSION"));
        assert!(
            package <= LAST_RELEASE_WITHOUT_MIRRORS || package >= MIRRORS_SINCE,
            "the package is {package:?}: a release carrying run mirrors must be at least MIRRORS_SINCE {MIRRORS_SINCE:?}, or the constant must say its number"
        );
    }
}
