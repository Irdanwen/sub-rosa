//! The account of a process without a window: the code CLI as a service on a
//! machine of the person's (lot C6.4, ADR-0130 addendum,
//! docs/runbooks/code-server.md).
//!
//! The same library, the same keyring slots, the same sealed revisions as the
//! app: sign-in by device code (the person approves in a browser elsewhere),
//! admission to the vault by the pairing of ADR-0050 (the one-use code this
//! machine prints is typed on an unlocked device), and a driver that runs a
//! pass when something is to leave, when the service's long wait says
//! something arrived (ADR-0109), and once a minute.
//!
//! Two things differ from the app, on purpose:
//!
//! - **It pulls only the class `artifact`.** A server needs the approval
//!   decisions and keys of its runs (and keeps the mirrors it writes), not
//!   the person's notes, chats or settings. The service filters by kind
//!   (`kind=artifact`, a cursor of its own, wire contract); the other
//!   classes never reach this machine's database. The vault root still
//!   decrypts them, which is why `serve` names the exposure (runbook).
//! - **No files, no room lane.** A server sends no file of its own; the
//!   compaction and the file lanes need the app's folders and stay the
//!   app's. The version gate of ADR-0110 §5 (which mirrors may leave) is
//!   refreshed here as the app's room lane refreshes it.

use super::*;

/// The class a server pulls (see the module's documentation).
pub const SERVER_KIND: &str = "artifact";

/// What `subrosa-code account status` prints: identity, never a secret.
#[derive(Serialize, Debug)]
pub struct Status {
    pub server: Option<String>,
    pub account_id: Option<String>,
    pub device_id: Option<String>,
    pub signed_in: bool,
    pub vault_open: bool,
    pub sync_enabled: bool,
    pub last_synced_at: Option<String>,
    pub last_sync_error: Option<String>,
}

pub async fn status(pool: &SqlitePool) -> Result<Status, AppError> {
    let row = query("SELECT server_url,account_id,device_id,enabled,last_synced_at,last_sync_error FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?;
    let server: Option<String> = row.get("server_url");
    let account_id: Option<String> = row.get("account_id");
    let (signed_in, vault_open) = match (server.as_deref(), account_id.as_deref()) {
        (Some(base), Some(id)) => (
            matches!(get_secret(base, id, "session"), Ok(Some(_)))
                || matches!(get_secret(base, id, DEVICE), Ok(Some(_))),
            vault_key_for(base, id).is_ok(),
        ),
        _ => (false, false),
    };
    Ok(Status {
        server,
        account_id,
        device_id: row.get("device_id"),
        signed_in,
        vault_open,
        sync_enabled: row.get::<i64, _>("enabled") == 1,
        last_synced_at: row.get("last_synced_at"),
        last_sync_error: row.get("last_sync_error"),
    })
}

/// Binds the library to the account service `server` (an `https` origin;
/// a loopback `http` one only in a debug build, as the app).
pub async fn configure(pool: &SqlitePool, server: &str) -> Result<String, AppError> {
    let _guard = SESSION_LOCK.lock().await;
    let base = validate_server(server)?;
    let row = query("SELECT server_url,account_id FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?;
    if row.get::<Option<String>, _>("account_id").is_some()
        && row.get::<Option<String>, _>("server_url").as_deref() != Some(&base)
    {
        return Err(error("account_bound"));
    }
    query("UPDATE account_sync_control SET server_url=? WHERE id=1")
        .bind(&base)
        .execute(pool)
        .await?;
    Ok(base)
}

/// A device-code sign-in under way: what the person opens elsewhere, and the
/// verifier only this process holds.
pub struct Login {
    pub shown: DeviceLogin,
    base: String,
    verifier: Redacted<String>,
}

/// Starts a sign-in by device code for this machine, named `device_name`.
pub async fn login_start(pool: &SqlitePool, device_name: &str) -> Result<Login, AppError> {
    let _guard = SESSION_LOCK.lock().await;
    if device_name.trim().is_empty() || device_name.len() > 100 {
        return Err(error("account_device_name_invalid"));
    }
    let base = login_server(pool).await?;
    let verifier = crypto::encode(&*crypto::random_key());
    let challenge = crypto::encode(&Sha256::digest(verifier.as_bytes()));
    let row = query("SELECT device_id,account_id FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?;
    let mut body = json!({"device_name":device_name,"challenge":challenge});
    if let (Some(device), Some(account)) = (
        row.get::<Option<String>, _>("device_id"),
        row.get::<Option<String>, _>("account_id"),
    ) {
        if let Ok(Some(secret)) = get_secret(&base, &account, DEVICE) {
            body["device_id"] = json!(device);
            body["device_secret"] = json!(secret.expose_str());
        }
    }
    let result = request(
        &base,
        None,
        reqwest::Method::POST,
        "/api/v1/device-login",
        Some(body),
    )
    .await?;
    let shown: DeviceLogin =
        serde_json::from_value(result).map_err(|_| error("account_response_invalid"))?;
    let verification = reqwest::Url::parse(&shown.verification_uri)
        .map_err(|_| error("account_response_invalid"))?;
    let origin = reqwest::Url::parse(&base).map_err(|_| error("account_response_invalid"))?;
    if verification.origin() != origin.origin() {
        return Err(error("account_response_invalid"));
    }
    Ok(Login {
        shown,
        base,
        verifier: Redacted::new(verifier),
    })
}

/// Asks once whether the person approved `login`; `authorization_pending`
/// until they do.
pub async fn login_exchange(pool: &SqlitePool, login: &Login) -> Result<(), AppError> {
    let _guard = SESSION_LOCK.lock().await;
    let row = query("SELECT server_url,account_id FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?;
    if row.get::<Option<String>, _>("server_url").as_deref() != Some(login.base.as_str()) {
        return Err(error("account_login_expired"));
    }
    let result = request(
        &login.base,
        None,
        reqwest::Method::POST,
        "/api/v1/device-login/exchange",
        Some(json!({"request_id":login.shown.request_id,"verifier":login.verifier.expose_str()})),
    )
    .await?;
    install_session(
        pool,
        &login.base,
        &row.get::<Option<String>, _>("account_id"),
        &result,
    )
    .await?;
    drop(_guard);
    note_vault_presence(pool).await;
    Ok(())
}

/// Starts the admission of this machine to the vault (ADR-0050): the code
/// it returns is typed on an unlocked device of the account, which seals
/// the vault key under the one-use secret inside it.
pub async fn pairing_start(pool: &SqlitePool) -> Result<pairing::PairingRequest, AppError> {
    pairing::start_with(pool).await
}

/// Asks once whether the unlocked device approved; `pairing_pending` until
/// it does. The vault key then lands in this machine's keyring.
pub async fn pairing_exchange(pool: &SqlitePool, request_id: &str) -> Result<(), AppError> {
    pairing::exchange_with(pool, request_id).await
}

/// Switches the synchronisation on for this library: only once the vault is
/// open here, as the app's switch.
pub async fn enable(pool: &SqlitePool) -> Result<(), AppError> {
    let _guard = SESSION_LOCK.lock().await;
    let s = session(pool).await?;
    let _key = vault_key(&s)?;
    let confirmed: i64 = query("SELECT recovery_confirmed FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?
        .get("recovery_confirmed");
    if confirmed == 0 {
        return Err(error("recovery_unconfirmed"));
    }
    sync::set_enabled(pool, true).await
}

/// Brings the Carpe Diem key the person put in the vault down to this
/// machine's store, checked against `/credits` (free) first, as the app's
/// restore. Never typed, never in an argument, an environment or a log.
pub async fn restore_key(pool: &SqlitePool) -> Result<(), AppError> {
    let (base, key) = sync::fetch_credential(pool).await?;
    crate::carpe_diem::settings::restore_headless(&base, &key).await
}

/// Signs this machine out: synchronisation off, every secret of the
/// account and the stored Carpe Diem key removed, and the service told
/// (or told at the next sign-in, as the app's farewell).
pub async fn logout(pool: &SqlitePool) -> Result<(), AppError> {
    let _guard = SESSION_LOCK.lock().await;
    let _refresh_guard = REFRESH_LOCK.lock().await;
    query("UPDATE account_sync_control SET enabled=0 WHERE id=1")
        .execute(pool)
        .await?;
    let row = query("SELECT server_url,account_id,device_id FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?;
    let mut result = Ok(());
    if let (Some(base), Some(id)) = (
        row.get::<Option<String>, _>("server_url"),
        row.get::<Option<String>, _>("account_id"),
    ) {
        let device = row.get::<Option<String>, _>("device_id");
        let proof = device
            .as_deref()
            .and_then(|_| get_secret(&base, &id, DEVICE).ok().flatten());
        result = clear_all_secrets(|kind| remove_secret(&base, &id, kind));
        if let (Some(device), Some(proof)) = (device.as_deref(), proof.as_ref()) {
            if !farewell_delivered(&base, device, proof).await {
                keep_farewell(&base, &id, device, proof);
            }
        }
    }
    let forgot = crate::carpe_diem::settings::forget_headless();
    result.and(forgot)
}

/// One pass of a server's synchronisation: receive the class it reads,
/// send what it wrote, judge the decisions that arrived (`code::approvals::
/// desk::settle`, inside `synchronize`).
pub async fn pass(pool: &SqlitePool) -> Result<sync::Summary, AppError> {
    let result = tokio::time::timeout(Duration::from_secs(45), pass_inner(pool))
        .await
        .unwrap_or_else(|_| Err(error("sync_timeout")));
    match &result {
        Ok(_) => {
            let _ = query(
                "UPDATE account_sync_control SET last_synced_at=?,last_sync_error=NULL WHERE id=1",
            )
            .bind(chrono::Utc::now().to_rfc3339())
            .execute(pool)
            .await;
        }
        Err(failure) => {
            let _ =
                query("UPDATE account_sync_control SET last_sync_error=? WHERE id=1 AND enabled=1")
                    .bind(&failure.code)
                    .execute(pool)
                    .await;
        }
    }
    result
}

async fn pass_inner(pool: &SqlitePool) -> Result<sync::Summary, AppError> {
    let Ok(_guard) = tokio::time::timeout(Duration::from_secs(10), SESSION_LOCK.lock()).await
    else {
        return Ok(sync::Summary::default());
    };
    let enabled: i64 = query("SELECT enabled FROM account_sync_control WHERE id=1")
        .fetch_one(pool)
        .await?
        .get("enabled");
    if enabled == 0 {
        return Ok(sync::Summary::default());
    }
    let s = session(pool).await?;
    let key = vault_key(&s)?;
    pass_with(pool, &s, &key).await
}

/// The work of a server's pass, once its session and vault key are in
/// hand: the gate of the mirrors, then a synchronisation of the class a
/// server reads, and that one alone.
pub(super) async fn pass_with(
    pool: &SqlitePool,
    s: &Session,
    key: &[u8; 32],
) -> Result<sync::Summary, AppError> {
    if let Err(failure) = storage::refresh_gate(pool, s).await {
        tracing::debug!(code = %failure.code, "server: the mirrors' gate was not refreshed");
    }
    sync::synchronize_kind(pool, s, key, Some(SERVER_KIND)).await
}

/// The driver of a server, until `stop` says so: a pass when woken
/// ([`poke`]: a mirror or an approval row was written), when the long wait
/// says the journal moved, and once a minute. A pass that cannot start (no
/// session, a locked vault, no network) holds the others off thirty
/// seconds, as the app's driver.
pub async fn drive(pool: SqlitePool, mut stop: tokio::sync::watch::Receiver<bool>) {
    let waiter = tokio::spawn(wait_on(pool.clone()));
    let ticker = {
        let pool = pool.clone();
        tokio::spawn(async move {
            loop {
                tokio::time::sleep(TICK).await;
                let waiting = sync::has_local_work(&pool).await.unwrap_or(false);
                LOCAL_WORK.store(waiting, std::sync::atomic::Ordering::Relaxed);
                if waiting && !held_off() {
                    poke();
                }
            }
        })
    };
    loop {
        tokio::select! {
            _ = WAKE.notified() => {}
            _ = tokio::time::sleep(QUIET_PASS) => {}
            _ = stop.changed() => {}
        }
        if *stop.borrow() {
            break;
        }
        if let Err(failure) = pass(&pool).await {
            hold_off(Duration::from_secs(30));
            if !matches!(
                failure.code.as_str(),
                "account_not_connected" | "vault_locked"
            ) {
                tracing::warn!(code = %failure.code, "server: synchronisation deferred");
            }
        }
    }
    waiter.abort();
    ticker.abort();
}

/// The long wait (ADR-0109) on a server: the app's waiter, over a pool.
async fn wait_on(pool: SqlitePool) {
    let get = move || {
        let pool = pool.clone();
        async move { Ok::<_, AppError>(pool) }
    };
    waiter_with(get, || 0).await;
}
