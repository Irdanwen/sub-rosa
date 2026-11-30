//! Carpe Diem settings storage + IPC.
//!
//! Two pieces of configuration drive the fork:
//! - `base_url` (NOT secret) — persisted as JSON in the app config dir.
//! - `api_key` (`cdm_…`, secret) — stored in the OS keychain via the `keyring`
//!   crate, never written to disk in plaintext and never returned to the
//!   frontend once saved (only a `has_api_key` boolean is exposed).
//!
//! The `june-api` sidecar ([`super::sidecar`]) reads [`base_url`] and
//! [`api_key`] at spawn time to point the backend at Carpe Diem.

use crate::domain::types::AppError;
use serde::{Deserialize, Serialize};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Mutex, OnceLock},
    time::Duration,
};
use tauri::{AppHandle, Manager, State};

use super::branding;
use crate::redacted::Redacted;

/// Credits to the dollar in the ACCOUNT's balance (`/v1/credits`,
/// `availableCredits`): 1 credit is $0.01. Not the unit of the sidecar's
/// model table (`code::router::CREDITS_PER_USD`, 1 credit is $0.001): the two
/// are both called "credits" and differ by a factor of ten.
pub const ACCOUNT_CREDITS_PER_USD: f64 = 100.0;

const SETTINGS_FILE: &str = "carpe-diem.json";
const KEYCHAIN_ACCOUNT: &str = "api-key";
const ACTIVE_CREDENTIAL: &str = "active-credential";
// Dedicated keychain service (separate from the dormant OS Accounts store) so
// the Carpe Diem key is clearly scoped. Debug builds use a `-dev` service to
// keep development credentials isolated from a release install.
#[cfg(not(debug_assertions))]
const KEYCHAIN_SERVICE: &str = "xyz.carpediem.subrosa.carpe-diem";
#[cfg(debug_assertions)]
const KEYCHAIN_SERVICE: &str = "xyz.carpediem.subrosa-dev.carpe-diem";
const MAX_API_KEY_CHARS: usize = 4_096;
const MAX_BASE_URL_CHARS: usize = 2_048;
const TEST_TIMEOUT: Duration = Duration::from_secs(20);

static CREDENTIAL_LOCK: Mutex<()> = Mutex::new(());

static SETTINGS: OnceLock<Mutex<CarpeDiemSettings>> = OnceLock::new();

/// Non-secret settings persisted to `carpe-diem.json`.
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct CarpeDiemSettings {
    #[serde(default = "default_base_url")]
    pub base_url: String,
}

impl Default for CarpeDiemSettings {
    fn default() -> Self {
        Self {
            base_url: default_base_url(),
        }
    }
}

/// What the frontend sees. The API key itself is never included — only whether
/// one is stored.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CarpeDiemSettingsDto {
    pub base_url: String,
    pub default_base_url: String,
    /// The two endpoint choices the Settings UI offers instead of a free-form
    /// URL, both built from the current base's operator root:
    /// - `router_base_url` — the `/router` best-price aggregator (chat routed to
    ///   the cheapest market, may leave Carpe Diem's confidential network);
    /// - `v1_base_url` — the `/v1` private rail (every request stays inside
    ///   Carpe Diem's confidential network, standard price).
    ///
    /// The UI stores whichever the user picks via `carpe_diem_set_base_url`.
    pub router_base_url: String,
    pub v1_base_url: String,
    pub has_api_key: bool,
    /// `"issued"` when the stored key was created by Carpe Diem for this
    /// device on the strength of the Sub Rosa account (ADR-0069), `None` for a
    /// key the person pasted or restored from the vault. The key itself never
    /// crosses; only where it came from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub key_origin: Option<&'static str>,
}

/// Result of the "Test connection" button — success plus an actionable message.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TestConnectionResult {
    pub ok: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model_count: Option<usize>,
    pub message: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// Live balance shown in the sidebar footer. `price_multiplier` is the
/// current Carpe Diem fraction of the upstream Venice rate (a global daily
/// factor that resets at 00:00 UTC); it is `None` when the public pricing
/// endpoint can't be read — the balance still shows without it. When the
/// stored key is a Venice key (no `cdm_` prefix) the balance comes from
/// Venice, converted to credits (1 credit = $0.01), and the factor is a
/// fixed 1.0 since Venice bills at full rate.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CarpeDiemCreditsDto {
    pub available_credits: f64,
    pub escrow_credits: f64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub price_multiplier: Option<f64>,
    /// The rail this balance is FOR (`"credits"` | `"prepaid"`), so the footer
    /// shows the balance that actually pays — not always the credits pool. The
    /// prepaid figure is the account's USDC converted to credits (1 credit =
    /// $0.01). `None` for Venice keys (no rails).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rail: Option<String>,
    /// When the ACTIVE rail is out of funds but the OTHER rail holds money, the
    /// rail to propose switching to (`"credits"` | `"prepaid"`). Lets the app
    /// offer a one-click switch instead of letting the request 402. `None` when
    /// the active rail can pay, or nothing is elsewhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub suggest_switch_to: Option<String>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetBaseUrlRequest {
    pub base_url: String,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetApiKeyRequest {
    pub api_key: String,
}

/// Managed state: only the on-disk path. The live values live in [`SETTINGS`]
/// (base URL) and the OS keychain (API key).
pub struct CarpeDiemState {
    config_path: PathBuf,
}

pub fn setup(app: &mut tauri::App) {
    let path = settings_path(app.handle());
    let loaded = load_from_disk(path.as_ref());
    set_mirror(loaded);
    app.manage(CarpeDiemState {
        config_path: path.unwrap_or_else(|| PathBuf::from(SETTINGS_FILE)),
    });
}

/// Loads `carpe-diem.json` from the app's config folder without an app handle:
/// the headless code CLI reads the same base URL the app would (ADR-0123).
pub fn load_from_config_dir(config_dir: &Path) {
    set_mirror(load_from_disk(Some(&config_dir.join(SETTINGS_FILE))));
}

// --- Values read by the sidecar --------------------------------------------

/// Current Carpe Diem base URL — the **inference rail** (falls back to the
/// default when unset/empty). This is what chat, embeddings, and audio
/// transcription hit, so a `/router` base routes them through the best-price
/// aggregator. Endpoints absent from `/router` derive their base from
/// [`catalog_base_url`] / [`operator_root`] instead.
pub fn base_url() -> String {
    let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    if let Ok(Some((base, _))) = active_credential() {
        return base;
    }
    legacy_base_url()
}

/// The base URL from `carpe-diem.json` alone, without reading the keychain:
/// for a headless code run whose key came from the environment, where a
/// keychain prompt would hang with no one to answer it (ADR-0123).
pub fn file_base_url() -> String {
    legacy_base_url()
}

fn legacy_base_url() -> String {
    let guard = mirror().lock().unwrap_or_else(|poison| poison.into_inner());
    let value = guard.base_url.trim().trim_end_matches('/').to_string();
    drop(guard);
    if value.is_empty() {
        default_base_url()
    } else {
        value
    }
}

/// Operator root: [`base_url`] minus a trailing `/router` or `/v1` rail segment
/// (e.g. `https://carpe-diem.xyz/api/operator`). Carpe Diem serves public
/// `/pricing` at this root, one level above either rail.
pub fn operator_root() -> String {
    operator_root_of(&base_url())
}

/// The `/v1` catalog rail, for endpoints Carpe Diem does NOT expose under the
/// `/router` best-price aggregator: the model catalog (`/models`), image/video
/// generation and the media proxy (`/image/*`, `/video/*`), and billing
/// (`/credits`, `/prepaid/*`). When the stored base targets `/router` this
/// rewrites it to `/v1`; a `/v1` base, a Venice-direct base, or a suffix-less
/// base is returned unchanged.
pub fn catalog_base_url() -> String {
    catalog_base_url_of(&base_url())
}

/// The catalog (`/v1`) form of the *default* base URL — the standard Carpe Diem
/// endpoint every account has. Used to tell a customized base apart from the
/// standard one, since only the catalog paths exist under `/v1`.
pub fn default_catalog_base_url() -> String {
    catalog_base_url_of(&default_base_url())
}

/// Pure core of [`operator_root`] (see it for semantics). Split out so it is
/// testable without touching the process-global settings mirror.
pub(crate) fn operator_root_of(base: &str) -> String {
    let base = base.trim_end_matches('/');
    base.strip_suffix("/router")
        .or_else(|| base.strip_suffix("/v1"))
        .unwrap_or(base)
        .to_string()
}

/// Pure core of [`catalog_base_url`] (see it for semantics).
pub(crate) fn catalog_base_url_of(base: &str) -> String {
    let base = base.trim_end_matches('/');
    match base.strip_suffix("/router") {
        Some(root) => format!("{root}/v1"),
        None => base.to_string(),
    }
}

/// The stored Carpe Diem API key, if any. Reads the OS keychain synchronously
/// (fine for the sidecar's setup path, which is not on the async runtime).
///
/// Wrapped in [`Redacted`] so it cannot be printed by a `{:?}` somebody adds
/// while debugging. Reading it is `expose_str()`, which is deliberately a word
/// that shows up in review.
pub fn api_key() -> Option<Redacted<String>> {
    credentials().map(|(_, key)| key)
}

fn legacy_api_key() -> Option<Redacted<String>> {
    #[cfg(debug_assertions)]
    if let Ok(key) = std::env::var("SUBROSA_DEV_API_KEY") {
        let key = key.trim().to_string();
        if !key.is_empty() {
            return Some(Redacted::new(key));
        }
    }
    keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
        .ok()
        .and_then(|entry| entry.get_password().ok())
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
        .map(Redacted::new)
}

type Credential = (String, Redacted<String>);

fn credential_snapshot(
    active: Result<Option<Credential>, AppError>,
    legacy: impl FnOnce() -> Option<Credential>,
) -> Option<Credential> {
    match active {
        Ok(Some((base, key))) => (!key.is_empty()).then_some((base, key)),
        Ok(None) => legacy(),
        // A locked, unavailable or corrupt paired slot must never resurrect a
        // legacy key, especially after the destination has changed.
        Err(_) => None,
    }
}

#[cfg(debug_assertions)]
fn override_active_credential(
    active: Result<Option<Credential>, AppError>,
    injected: Option<String>,
) -> Result<Option<Credential>, AppError> {
    active.map(|pair| {
        pair.map(|(base, key)| {
            let key = injected
                .map(|k| k.trim().to_string())
                .filter(|k| !k.is_empty())
                .map(Redacted::new)
                .unwrap_or(key);
            (base, key)
        })
    })
}

/// Snapshot destination and key under the same lock used for activation and
/// legacy settings writes. Only an explicit NoEntry permits legacy fallback.
pub fn credentials() -> Option<Credential> {
    let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    let active = active_credential();
    #[cfg(debug_assertions)]
    let active = override_active_credential(active, std::env::var("SUBROSA_DEV_API_KEY").ok());
    credential_snapshot(active, || {
        legacy_api_key().map(|key| (legacy_base_url(), key))
    })
}

/// Whether the app has enough configuration to run (a key is present).
pub fn is_configured() -> bool {
    api_key().is_some()
}

// --- IPC commands ----------------------------------------------------------

#[tauri::command]
pub fn carpe_diem_get_settings() -> CarpeDiemSettingsDto {
    dto()
}

#[tauri::command]
pub fn carpe_diem_set_base_url(
    app: AppHandle,
    state: State<'_, CarpeDiemState>,
    request: SetBaseUrlRequest,
) -> Result<CarpeDiemSettingsDto, AppError> {
    let base_url = validate_base_url(&request.base_url)?;
    {
        let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((_, key)) = active_credential()? {
            // Switching rail keeps the key's provenance: an issued key stays
            // one, and sign-out still knows to revoke it.
            store_active_credential_with(&base_url, &key, issued_meta().as_ref())?;
        }
        persist(
            &state.config_path,
            &CarpeDiemSettings {
                base_url: base_url.clone(),
            },
        )?;
        replace_mirror(CarpeDiemSettings { base_url });
    }
    super::sidecar::on_settings_changed(&app);
    Ok(dto())
}

#[tauri::command]
pub async fn carpe_diem_set_api_key(
    app: AppHandle,
    request: SetApiKeyRequest,
) -> Result<CarpeDiemSettingsDto, AppError> {
    let key = normalize_api_key(&request.api_key)?;
    tokio::task::spawn_blocking(move || -> Result<(), AppError> {
        let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        if let Some((base, _)) = active_credential()? {
            store_active_credential(&base, &Redacted::new(key))
        } else {
            keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT)
                .and_then(|entry| entry.set_password(&key))
                .map_err(|_| credential_error())
        }
    })
    .await
    .map_err(|_| credential_error())??;
    super::sidecar::on_settings_changed(&app);
    Ok(dto())
}

#[tauri::command]
pub async fn carpe_diem_clear_api_key(app: AppHandle) -> Result<CarpeDiemSettingsDto, AppError> {
    tokio::task::spawn_blocking(|| -> Result<(), AppError> {
        let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        let base = active_credential()?
            .map(|(base, _)| base)
            .unwrap_or_else(legacy_base_url);
        // Always tombstone, including legacy-only installs. A failed legacy
        // delete must not make a cleared credential usable again.
        store_active_credential(&base, &Redacted::new(String::new()))?;
        if let Ok(entry) = keyring::Entry::new(KEYCHAIN_SERVICE, KEYCHAIN_ACCOUNT) {
            let _ = entry.delete_credential();
        }
        Ok(())
    })
    .await
    .map_err(|_| credential_error())??;
    super::sidecar::on_settings_changed(&app);
    // Nothing else to tell: the key is only ever used from this process now.
    Ok(dto())
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamReachability {
    /// The configured base answered anything at all over TLS.
    pub reachable: bool,
    /// One sentence for the banner when it did not.
    pub message: Option<String>,
}

/// Is the configured endpoint reachable right now? A cheap, unauthenticated
/// request: the answer is about the network, not the key. The webview asks
/// this while a note is waiting in transit, to say "you are offline" instead
/// of showing a failed note with a transport error in it, and to know when
/// "Retry all" has a chance.
#[tauri::command]
pub async fn carpe_diem_probe_upstream() -> Result<UpstreamReachability, AppError> {
    let base = base_url();
    if base.trim().is_empty() {
        return Ok(UpstreamReachability {
            reachable: false,
            message: Some("No endpoint is configured.".to_string()),
        });
    }
    let client = crate::http_client::anonymous(std::time::Duration::from_secs(6))
        .build()
        .map_err(|error| AppError::new("carpe_diem_http_client", error.to_string()))?;
    let url = format!("{}/models", catalog_base_url());
    match client.head(&url).send().await {
        // Any HTTP answer means the network and the host are there; a 401 or
        // a 404 is still "reachable", and is the key's or the URL's problem.
        Ok(_) => Ok(UpstreamReachability {
            reachable: true,
            message: None,
        }),
        Err(error) => Ok(UpstreamReachability {
            reachable: false,
            message: Some(if error.is_timeout() {
                "The endpoint did not answer in time.".to_string()
            } else {
                "The endpoint could not be reached.".to_string()
            }),
        }),
    }
}

#[tauri::command]
pub async fn carpe_diem_test_connection() -> Result<TestConnectionResult, AppError> {
    let Some((base, key)) = credentials() else {
        return Ok(TestConnectionResult {
            ok: false,
            model_count: None,
            message: "No API key set yet. Enter your Carpe Diem key (cdm_…) first.".to_string(),
            code: Some("no_api_key".to_string()),
        });
    };

    let client = crate::http_client::credentialed(TEST_TIMEOUT)
        .build()
        .map_err(|error| AppError::new("carpe_diem_http_client", error.to_string()))?;
    let base = base.trim_end_matches('/').to_string();
    // The catalog lives only on the `/v1` rail; the chat probe below uses the
    // inference rail (`base`) so the test exercises whatever chat actually hits.
    let catalog = catalog_base_url_of(&base);

    // 1) Reachability + catalog size (public on Carpe Diem, so proves the URL).
    let model_count = match client
        .get(format!("{catalog}/models"))
        .bearer_auth(key.expose_str())
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => response
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|value| {
                value
                    .get("data")
                    .and_then(|data| data.as_array())
                    .map(|models| models.len())
            }),
        Ok(_) => None,
        Err(error) => {
            return Ok(unreachable_result(&base, error.is_timeout(), None));
        }
    };

    // 2) A minimal authenticated completion validates the key AND credits.
    let body = serde_json::json!({
        "model": crate::providers::DEFAULT_GENERATION_MODEL,
        "messages": [{ "role": "user", "content": "ping" }],
        "max_tokens": 1,
    });
    match client
        .post(format!("{base}/chat/completions"))
        .bearer_auth(key.expose_str())
        .json(&body)
        .send()
        .await
    {
        Ok(response) if response.status().is_success() => Ok(TestConnectionResult {
            ok: true,
            model_count,
            message: match model_count {
                Some(count) => format!("Connected. {count} models available."),
                None => "Connected.".to_string(),
            },
            code: None,
        }),
        Ok(response) => {
            let (code, message) = match response.status().as_u16() {
                401 | 403 => (
                    "invalid_key",
                    "The API key was rejected. Check that you pasted the full cdm_ key.",
                ),
                402 => (
                    "insufficient_credits",
                    "The key is valid but has no credits. Add credits in the Carpe Diem dashboard.",
                ),
                404 => (
                    "endpoint_or_model",
                    "Endpoint or model not found. Check that the base URL is correct.",
                ),
                429 => ("rate_limited", "Rate limited. Try again in a moment."),
                _ => (
                    "upstream_error",
                    "The endpoint returned an error. Try again.",
                ),
            };
            Ok(TestConnectionResult {
                ok: false,
                model_count,
                message: message.to_string(),
                code: Some(code.to_string()),
            })
        }
        Err(error) => Ok(unreachable_result(&base, error.is_timeout(), model_count)),
    }
}

#[tauri::command]
pub async fn carpe_diem_get_credits() -> Result<CarpeDiemCreditsDto, AppError> {
    let Some((base, key)) = credentials() else {
        return Err(AppError::new(
            "carpe_diem_no_api_key",
            "No Carpe Diem API key is stored yet.",
        ));
    };

    let client = crate::http_client::credentialed(TEST_TIMEOUT)
        .build()
        .map_err(|error| AppError::new("carpe_diem_http_client", error.to_string()))?;
    // Billing (`/credits`, `/prepaid/*`, `/api_keys/rate_limits`) and pricing
    // live only on the `/v1` rail, never `/router`.
    let base = catalog_base_url_of(&base);

    // Route by key prefix (the fork's rule): `cdm_` keys talk to Carpe Diem;
    // any other key is a Venice key pointed straight at api.venice.ai, which
    // bills at full rate — hence the fixed ×1.00 factor on that path.
    if key.expose_str().starts_with("cdm_") {
        let credits = carpe_diem_credits(&client, &base, key.expose_str()).await;
        // Every reading the app makes also feeds the low-balance alert, so it
        // needs no timer of its own.
        if let (Ok(dto), Some(app)) = (&credits, super::sidecar::app_handle()) {
            super::low_balance::observe(&app, dto.available_credits);
        }
        credits
    } else {
        venice_credits(&client, &base, key.expose_str()).await
    }
}

async fn carpe_diem_credits(
    client: &reqwest::Client,
    base: &str,
    key: &str,
) -> Result<CarpeDiemCreditsDto, AppError> {
    let credits = client
        .get(format!("{base}/credits"))
        .bearer_auth(key)
        .send()
        .await
        .map_err(|error| AppError::new("carpe_diem_credits_unreachable", error.to_string()))?
        .error_for_status()
        .map_err(|error| AppError::new("carpe_diem_credits_failed", error.to_string()))?
        .json::<serde_json::Value>()
        .await
        .map_err(|error| AppError::new("carpe_diem_credits_failed", error.to_string()))?;

    // `availableCredits` (escrow − pending − holds) is the only spendable
    // figure; `escrowCredits` includes charges the user can't spend against.
    let pool_available = credits
        .get("availableCredits")
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| {
            AppError::new(
                "carpe_diem_credits_failed",
                "The credits response is missing availableCredits.",
            )
        })?;
    let pool_escrow = credits
        .get("escrowCredits")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(pool_available);
    let pool_usdc = credits
        .get("availableUsdc")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(pool_available / ACCOUNT_CREDITS_PER_USD);

    // Rail-aware: the footer must show the balance that ACTUALLY pays, not always
    // the credits pool — a prepaid rail spends the prepaid account, and showing
    // the (unused) pool there is exactly what hid the empty-rail 402. Best-effort:
    // default to the pool if the rail endpoints are absent.
    let rail_json = billing_get_json(client, &format!("{base}/prepaid/rail"), key)
        .await
        .ok();
    let raw_rail = rail_json
        .as_ref()
        .and_then(|value| value.get("rail").and_then(serde_json::Value::as_str))
        .unwrap_or("credits");
    let has_prepaid = rail_json
        .as_ref()
        .and_then(|value| {
            value
                .get("hasPrepaidAccount")
                .and_then(serde_json::Value::as_bool)
        })
        .unwrap_or(false);
    let rail = effective_rail(raw_rail, has_prepaid);

    // Always read the prepaid balance: it's the active balance on the prepaid
    // rail AND the "funds elsewhere" signal that drives the switch proposal.
    let prepaid_usdc = billing_get_json(client, &format!("{base}/prepaid/status"), key)
        .await
        .ok()
        .and_then(|value| parse_decimal(value.get("usdcBalance")))
        .unwrap_or(0.0);

    let (available_credits, escrow_credits) = if rail == "prepaid" {
        // Prepaid account USDC → credits-equivalent (1 credit = $0.01).
        let credits_equiv = prepaid_usdc * 100.0;
        (credits_equiv, credits_equiv)
    } else {
        (pool_available, pool_escrow)
    };

    // Proactive: when the active rail can't pay but the other rail holds money,
    // tell the app which rail to offer switching to — instead of a bare 402.
    let suggest_switch_to = suggest_switch(rail, prepaid_usdc, pool_usdc).map(str::to_string);

    // Pricing is public and lives at the operator root (the base URL minus its
    // /v1 suffix). The multiplier is global for the day, so any entry is
    // representative.
    let pricing_base = base.strip_suffix("/v1").unwrap_or(base);
    let price_multiplier = match client.get(format!("{pricing_base}/pricing")).send().await {
        Ok(response) if response.status().is_success() => response
            .json::<serde_json::Value>()
            .await
            .ok()
            .and_then(|pricing| first_multiplier(&pricing)),
        _ => None,
    };

    Ok(CarpeDiemCreditsDto {
        available_credits,
        escrow_credits,
        price_multiplier,
        rail: Some(rail.to_string()),
        suggest_switch_to,
    })
}

/// The rail that actually pays: `"auto"` resolves to the prepaid account when
/// one is registered, else the credits pool. Mirrors `deriveBilling` in the
/// frontend so the footer balance and the Payment panel agree.
fn effective_rail(rail: &str, has_prepaid_account: bool) -> &'static str {
    match rail {
        "prepaid" => "prepaid",
        "credits" => "credits",
        _ if has_prepaid_account => "prepaid",
        _ => "credits",
    }
}

/// If the ACTIVE rail can't cover even a trivial request (< 1 cent) but the
/// OTHER rail holds funds, which rail to propose switching to — else `None`.
/// Both balances are in USDC.
fn suggest_switch(rail: &str, prepaid_usdc: f64, pool_usdc: f64) -> Option<&'static str> {
    const MIN_SPENDABLE_USDC: f64 = 0.01;
    let (active, other, other_rail) = if rail == "prepaid" {
        (prepaid_usdc, pool_usdc, "credits")
    } else {
        (pool_usdc, prepaid_usdc, "prepaid")
    };
    if active < MIN_SPENDABLE_USDC && other >= MIN_SPENDABLE_USDC {
        Some(other_rail)
    } else {
        None
    }
}

async fn venice_credits(
    client: &reqwest::Client,
    base: &str,
    key: &str,
) -> Result<CarpeDiemCreditsDto, AppError> {
    // `/billing/balance` needs an ADMIN key, so read the balances off
    // `/api_keys/rate_limits`, which any INFERENCE key may call.
    let rate_limits = client
        .get(format!("{base}/api_keys/rate_limits"))
        .bearer_auth(key)
        .send()
        .await
        .map_err(|error| AppError::new("carpe_diem_credits_unreachable", error.to_string()))?
        .error_for_status()
        .map_err(|error| AppError::new("carpe_diem_credits_failed", error.to_string()))?
        .json::<serde_json::Value>()
        .await
        .map_err(|error| AppError::new("carpe_diem_credits_failed", error.to_string()))?;

    let available_credits = venice_available_credits(&rate_limits).ok_or_else(|| {
        AppError::new(
            "carpe_diem_credits_failed",
            "The rate-limits response is missing balances.",
        )
    })?;

    Ok(CarpeDiemCreditsDto {
        available_credits,
        escrow_credits: available_credits,
        price_multiplier: Some(1.0),
        rail: None,
        suggest_switch_to: None,
    })
}

/// Rail-aware payment view for the Settings › Carpe Diem "Payment" panel.
///
/// Carpe Diem bills through one of two rails the user owns: a self-custodial
/// **prepaid account** (USDC, withdrawable) and a non-refundable **credits**
/// pool (1 credit = $0.01), plus x402 for agents. `rail` = `"auto"` prefers the
/// prepaid account when one is registered; and when `rail_fallback` is false, an
/// **empty active rail returns 402 even if the other rail has funds**. Surfacing
/// all of this is the whole point of the panel: an empty prepaid account while
/// credits sit unused is exactly what silently 402s a request while the balance
/// *looks* fine (the sidebar footer shows the credits pool, not the active
/// rail). Carpe Diem keys only — Venice keys have no rails.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CarpeDiemBillingDto {
    /// The shared, non-refundable credits pool.
    pub available_credits: f64,
    /// The same pool in dollars (`availableUsdc`).
    pub available_usdc: f64,
    /// The separate self-custodial prepaid account (USDC).
    pub prepaid_registered: bool,
    pub prepaid_usdc_balance: f64,
    /// Active rail: `"auto" | "credits" | "prepaid"`.
    pub rail: String,
    /// Whether an empty active rail falls back to the other one.
    pub rail_fallback: bool,
    pub has_prepaid_account: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SetRailRequest {
    pub rail: String,
}

/// Aggregate the rail-aware billing view (credits pool + prepaid account +
/// active rail). Carpe Diem keys only.
#[tauri::command]
pub async fn carpe_diem_get_billing() -> Result<CarpeDiemBillingDto, AppError> {
    let (base, key, client) = billing_ctx()?;
    fetch_billing(&client, &base, key.expose_str()).await
}

/// Switch the active payment rail (`auto` / `credits` / `prepaid`) and return
/// the refreshed billing view. This is the in-app escape hatch for the "empty
/// prepaid, unused credits" trap: force `credits` to spend the pool.
#[tauri::command]
pub async fn carpe_diem_set_rail(request: SetRailRequest) -> Result<CarpeDiemBillingDto, AppError> {
    let rail = request.rail.trim();
    if !matches!(rail, "auto" | "credits" | "prepaid") {
        return Err(AppError::new(
            "carpe_diem_invalid_rail",
            "Rail must be auto, credits, or prepaid.",
        ));
    }
    let (base, key, client) = billing_ctx()?;
    client
        .post(format!("{base}/prepaid/rail"))
        .bearer_auth(key.expose_str())
        .json(&serde_json::json!({ "rail": rail }))
        .send()
        .await
        .map_err(|error| AppError::new("carpe_diem_billing_unreachable", error.to_string()))?
        .error_for_status()
        .map_err(|error| AppError::new("carpe_diem_set_rail_failed", error.to_string()))?;
    fetch_billing(&client, &base, key.expose_str()).await
}

/// Opens the Carpe Diem dashboard, where credits are actually bought. This is
/// the "add credits" affordance behind every depleted-balance notice; upstream
/// June opened an OS Accounts checkout instead.
///
/// Routes through Rust rather than an anchor: the webview installs no
/// new-window handler, so `target="_blank"` links are silently dropped.
#[tauri::command]
pub fn carpe_diem_open_dashboard() -> Result<(), AppError> {
    crate::os_accounts::open_in_browser(branding::CARPE_DIEM_DASHBOARD_URL)
}

/// Opens the "Top up" tab of the Sub Rosa account site. It explains what the
/// credits are and hands over to Carpe Diem's card payment page (or its USDC
/// deposit for a wallet key); the app itself sells nothing. The app's own
/// path is the Add credits sheet (`carpe_diem::billing`).
#[tauri::command]
pub async fn carpe_diem_open_top_up(app: tauri::AppHandle) -> Result<(), AppError> {
    let origin = crate::account::site_origin(&app).await;
    crate::os_accounts::open_in_browser(&top_up_url(&origin))
}

fn top_up_url(origin: &str) -> String {
    format!("{}/account/top-up", origin.trim_end_matches('/'))
}

/// Shared setup for the billing commands: the base URL, a `cdm_` key, and an
/// HTTP client. Rejects Venice keys (no payment rails there).
fn billing_ctx() -> Result<(String, Redacted<String>, reqwest::Client), AppError> {
    let Some((base, key)) = credentials() else {
        return Err(AppError::new(
            "carpe_diem_no_api_key",
            "No Carpe Diem API key is stored yet.",
        ));
    };
    if !key.expose_str().starts_with("cdm_") {
        return Err(AppError::new(
            "carpe_diem_billing_unsupported",
            "Payment rails apply to Carpe Diem keys only.",
        ));
    }
    // Billing endpoints (`/credits`, `/prepaid/*`) live only on the `/v1` rail.
    let base = catalog_base_url_of(&base);
    let client = crate::http_client::credentialed(TEST_TIMEOUT)
        .build()
        .map_err(|error| AppError::new("carpe_diem_http_client", error.to_string()))?;
    Ok((base, key, client))
}

async fn fetch_billing(
    client: &reqwest::Client,
    base: &str,
    key: &str,
) -> Result<CarpeDiemBillingDto, AppError> {
    // The credits pool is authoritative — a shape change here is a real error.
    let credits = billing_get_json(client, &format!("{base}/credits"), key).await?;
    let available_credits = credits
        .get("availableCredits")
        .and_then(serde_json::Value::as_f64)
        .ok_or_else(|| {
            AppError::new(
                "carpe_diem_billing_failed",
                "The credits response is missing availableCredits.",
            )
        })?;
    let available_usdc = credits
        .get("availableUsdc")
        .and_then(serde_json::Value::as_f64)
        .unwrap_or(available_credits / ACCOUNT_CREDITS_PER_USD);

    // Rail + prepaid status are best-effort: a partial account (no prepaid) must
    // still render a credits-only picture, never break the panel.
    let rail_json = billing_get_json(client, &format!("{base}/prepaid/rail"), key)
        .await
        .ok();
    let (rail, rail_fallback, has_prepaid_account) = rail_json
        .as_ref()
        .map(|value| {
            (
                value
                    .get("rail")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("auto")
                    .to_string(),
                value
                    .get("fallback")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
                value
                    .get("hasPrepaidAccount")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false),
            )
        })
        .unwrap_or_else(|| ("credits".to_string(), false, false));

    let status_json = billing_get_json(client, &format!("{base}/prepaid/status"), key)
        .await
        .ok();
    let prepaid_registered = status_json
        .as_ref()
        .and_then(|value| value.get("registered").and_then(serde_json::Value::as_bool))
        .unwrap_or(false);
    let prepaid_usdc_balance = status_json
        .as_ref()
        .and_then(|value| parse_decimal(value.get("usdcBalance")))
        .unwrap_or(0.0);

    Ok(CarpeDiemBillingDto {
        available_credits,
        available_usdc,
        prepaid_registered,
        prepaid_usdc_balance,
        rail,
        rail_fallback,
        has_prepaid_account,
    })
}

async fn billing_get_json(
    client: &reqwest::Client,
    url: &str,
    key: &str,
) -> Result<serde_json::Value, AppError> {
    client
        .get(url)
        .bearer_auth(key)
        .send()
        .await
        .map_err(|error| AppError::new("carpe_diem_billing_unreachable", error.to_string()))?
        .error_for_status()
        .map_err(|error| AppError::new("carpe_diem_billing_failed", error.to_string()))?
        .json::<serde_json::Value>()
        .await
        .map_err(|error| AppError::new("carpe_diem_billing_failed", error.to_string()))
}

/// Carpe Diem returns on-chain USDC amounts as 6-decimal STRINGS
/// (e.g. `"4.642904"`); tolerate a bare number too.
fn parse_decimal(value: Option<&serde_json::Value>) -> Option<f64> {
    let value = value?;
    value.as_f64().or_else(|| {
        value
            .as_str()
            .and_then(|text| text.trim().parse::<f64>().ok())
    })
}

// --- internals -------------------------------------------------------------

fn first_multiplier(pricing: &serde_json::Value) -> Option<f64> {
    ["models", "fixedCost"].iter().find_map(|section| {
        pricing
            .get(section)?
            .as_array()?
            .iter()
            .find_map(|entry| entry.get("multiplier").and_then(serde_json::Value::as_f64))
    })
}

/// Venice balances are dollar-denominated (USD prepaid + DIEM, which is ≈ USD);
/// 1 credit = $0.01, so the spendable total converts at ×100. `DIEM` is null
/// when the account isn't staking — treat each missing bucket as zero, but
/// require at least one so a shape change surfaces as an error, not "0 credits".
fn venice_available_credits(rate_limits: &serde_json::Value) -> Option<f64> {
    let balances = rate_limits.get("data")?.get("balances")?;
    let usd = balances.get("USD").and_then(serde_json::Value::as_f64);
    let diem = balances.get("DIEM").and_then(serde_json::Value::as_f64);
    if usd.is_none() && diem.is_none() {
        return None;
    }
    Some((usd.unwrap_or(0.0) + diem.unwrap_or(0.0)) * ACCOUNT_CREDITS_PER_USD)
}

fn unreachable_result(
    base: &str,
    timeout: bool,
    model_count: Option<usize>,
) -> TestConnectionResult {
    let message = if timeout {
        format!("{base} timed out. Check your connection and the base URL.")
    } else {
        format!("Couldn't reach {base}. Check the base URL and your connection.")
    };
    TestConnectionResult {
        ok: false,
        model_count,
        message,
        code: Some("unreachable".to_string()),
    }
}

fn dto() -> CarpeDiemSettingsDto {
    let root = operator_root();
    CarpeDiemSettingsDto {
        base_url: base_url(),
        default_base_url: default_base_url(),
        router_base_url: format!("{root}/router"),
        v1_base_url: format!("{root}/v1"),
        has_api_key: api_key().is_some(),
        key_origin: issued_meta().map(|_| "issued"),
    }
}

fn default_base_url() -> String {
    branding::CARPE_DIEM_DEFAULT_BASE_URL.to_string()
}

fn mirror() -> &'static Mutex<CarpeDiemSettings> {
    SETTINGS.get_or_init(|| Mutex::new(CarpeDiemSettings::default()))
}

fn set_mirror(settings: CarpeDiemSettings) {
    replace_mirror(settings);
}

fn replace_mirror(settings: CarpeDiemSettings) {
    // Recover a poisoned lock so a prior panic can't silently drop settings
    // updates (which would diverge the in-memory mirror from disk).
    let mut current = mirror().lock().unwrap_or_else(|poison| poison.into_inner());
    *current = settings;
}

fn settings_path(app: &AppHandle) -> Option<PathBuf> {
    app.path()
        .app_config_dir()
        .ok()
        .map(|dir| dir.join(SETTINGS_FILE))
}

fn load_from_disk(path: Option<&PathBuf>) -> CarpeDiemSettings {
    let Some(path) = path else {
        return CarpeDiemSettings::default();
    };
    fs::read_to_string(path)
        .ok()
        .and_then(|raw| serde_json::from_str::<CarpeDiemSettings>(&raw).ok())
        .map(|settings| CarpeDiemSettings {
            base_url: {
                let trimmed = settings.base_url.trim().trim_end_matches('/');
                if trimmed.is_empty() {
                    default_base_url()
                } else {
                    trimmed.to_string()
                }
            },
        })
        .unwrap_or_default()
}

fn persist(path: &PathBuf, settings: &CarpeDiemSettings) -> Result<(), AppError> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|error| AppError::new("carpe_diem_settings_save", error.to_string()))?;
    }
    let serialized = serde_json::to_string_pretty(settings)
        .map_err(|error| AppError::new("carpe_diem_settings_save", error.to_string()))?;
    fs::write(path, serialized)
        .map_err(|error| AppError::new("carpe_diem_settings_save", error.to_string()))
}

fn validate_base_url(raw: &str) -> Result<String, AppError> {
    let value = raw.trim().trim_end_matches('/');
    if value.is_empty() {
        return Err(AppError::new(
            "carpe_diem_base_url_required",
            "Enter a base URL.",
        ));
    }
    if !(value.starts_with("http://") || value.starts_with("https://")) {
        return Err(AppError::new(
            "carpe_diem_base_url_invalid",
            "The base URL must start with http:// or https://.",
        ));
    }
    if value.chars().count() > MAX_BASE_URL_CHARS
        || value.chars().any(|c| c.is_control() || c.is_whitespace())
    {
        return Err(AppError::new(
            "carpe_diem_base_url_invalid",
            "That base URL is not valid.",
        ));
    }
    // Require a non-empty host after the scheme (rejects `http://` and `https:///…`).
    let host = value
        .strip_prefix("https://")
        .or_else(|| value.strip_prefix("http://"))
        .unwrap_or("")
        .split('/')
        .next()
        .unwrap_or("");
    if host.is_empty() {
        return Err(AppError::new(
            "carpe_diem_base_url_invalid",
            "The base URL is missing a host.",
        ));
    }
    // Every request to this base carries the `cdm_` key as a bearer token. Over
    // plain http that key crosses the network in the clear, and a base URL is
    // pasted once and then forgotten — so the check has to happen here, not in
    // the user's memory. Loopback is exempt: it never leaves the machine, and
    // it is how a self-hosted or development backend is reached.
    if value.starts_with("http://") && !is_loopback_host(host) {
        return Err(AppError::new(
            "carpe_diem_base_url_insecure",
            "Use https:// for this address. Your API key travels with every request, and http would send it in the clear.",
        ));
    }
    Ok(value.to_string())
}

/// Whether `host` (an authority, so possibly `name:port`) names this machine.
///
/// Matched on the host part only, and on the whole of it: `127.0.0.1.evil.com`
/// and `localhost.attacker.net` resolve wherever their owner wants and are not
/// loopback, however they read.
fn is_loopback_host(host: &str) -> bool {
    let name = match host.rsplit_once(':') {
        // `[::1]:8080` — the bracketed form is the only one where a colon can
        // appear inside the host itself.
        Some((left, right)) if right.chars().all(|c| c.is_ascii_digit()) && !right.is_empty() => {
            left
        }
        _ => host,
    };
    let name = name.trim_start_matches('[').trim_end_matches(']');
    name.eq_ignore_ascii_case("localhost")
        || name == "127.0.0.1"
        || name == "::1"
        || name
            .parse::<std::net::IpAddr>()
            .is_ok_and(|address| address.is_loopback())
}

fn normalize_api_key(raw: &str) -> Result<String, AppError> {
    let value = raw.trim();
    if value.is_empty() {
        return Err(AppError::new(
            "carpe_diem_api_key_required",
            "Enter your Carpe Diem API key (cdm_…).",
        ));
    }
    if value.chars().count() > MAX_API_KEY_CHARS || value.chars().any(|c| c.is_control()) {
        return Err(AppError::new(
            "carpe_diem_api_key_invalid",
            "That does not look like a valid API key.",
        ));
    }
    Ok(value.to_string())
}

/// The URL and key form one atomic keychain value after vault activation.
/// Updating them in separate files leaves a crash window which sends the new
/// key to the old endpoint (or the old key to the new endpoint).
fn credential_error() -> AppError {
    AppError::new(
        "carpe_diem_keychain",
        "Your system credential store is unavailable.",
    )
}

fn decode_active_credential(
    raw: Result<String, keyring::Error>,
) -> Result<Option<Credential>, AppError> {
    let raw = match raw {
        Ok(raw) => zeroize::Zeroizing::new(raw),
        Err(keyring::Error::NoEntry) => return Ok(None),
        Err(_) => return Err(credential_error()),
    };
    let value: serde_json::Value = serde_json::from_str(&raw).map_err(|_| credential_error())?;
    let base = value["base_url"].as_str().ok_or_else(credential_error)?;
    let key = value["api_key"].as_str().ok_or_else(credential_error)?;
    let base = validate_base_url(base).map_err(|_| credential_error())?;
    if key.chars().count() > MAX_API_KEY_CHARS {
        return Err(credential_error());
    }
    Ok(Some((base, Redacted::new(key.to_string()))))
}

fn active_credential() -> Result<Option<Credential>, AppError> {
    decode_active_credential(
        keyring::Entry::new(KEYCHAIN_SERVICE, ACTIVE_CREDENTIAL)
            .and_then(|entry| entry.get_password()),
    )
}
fn store_active_credential(base: &str, key: &Redacted<String>) -> Result<(), AppError> {
    store_active_credential_with(base, key, None)
}

/// Where a stored key came from, kept next to it in the same atomic keychain
/// value so the two cannot disagree. Only issued keys carry one: every other
/// write (a paste, a vault restore, a clear) drops it, which is right, because
/// the key it described is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct IssuedMeta {
    /// Carpe Diem's id for the key, for support and for revocation by id.
    pub key_id: String,
}

fn decode_issued_meta(raw: &str) -> Option<IssuedMeta> {
    let value: serde_json::Value = serde_json::from_str(raw).ok()?;
    if value["origin"].as_str() != Some("issued") || value["api_key"].as_str()?.is_empty() {
        return None;
    }
    let key_id = value["key_id"].as_str()?;
    (!key_id.is_empty() && key_id.len() <= 100).then(|| IssuedMeta {
        key_id: key_id.to_string(),
    })
}

/// The provenance of the stored key, when Carpe Diem issued it for this device.
pub(crate) fn issued_meta() -> Option<IssuedMeta> {
    keyring::Entry::new(KEYCHAIN_SERVICE, ACTIVE_CREDENTIAL)
        .and_then(|entry| entry.get_password())
        .ok()
        .map(zeroize::Zeroizing::new)
        .and_then(|raw| decode_issued_meta(&raw))
}

fn store_active_credential_with(
    base: &str,
    key: &Redacted<String>,
    meta: Option<&IssuedMeta>,
) -> Result<(), AppError> {
    let mut json = serde_json::json!({"base_url":base,"api_key":key.expose_str()});
    if let Some(meta) = meta {
        json["origin"] = serde_json::json!("issued");
        json["key_id"] = serde_json::json!(meta.key_id);
    }
    let value = zeroize::Zeroizing::new(json.to_string());
    keyring::Entry::new(KEYCHAIN_SERVICE, ACTIVE_CREDENTIAL)
        .and_then(|entry| entry.set_password(&value))
        .map_err(|_| {
            AppError::new(
                "carpe_diem_keychain",
                "Your system credential store is unavailable.",
            )
        })
}

/// Free authenticated validation precedes atomic activation. Public /models
/// cannot validate a credential. This path supports Carpe Diem /credits only.
pub(crate) async fn restore_account_credential(
    app: &AppHandle,
    base: &str,
    key: &str,
) -> Result<(), AppError> {
    activate_verified_credential(app, base, key, None).await
}

/// A key restored from the vault on a server of the code CLI (lot C6.4,
/// `account::headless`): the same checks as [`activate_verified_credential`]
/// (a Carpe Diem key, answering an authenticated `/credits`), then the same
/// keychain value, with no engine to restart (a run starts its own).
#[cfg(desktop)]
pub(crate) async fn restore_headless(base: &str, key: &Redacted<String>) -> Result<(), AppError> {
    let base_url = validate_base_url(base)?;
    let key = Redacted::new(normalize_api_key(key.expose_str())?);
    require_carpe_diem_key(&key)?;
    match check_credits(&base_url, &key).await {
        CreditsCheck::Accepted => {}
        CreditsCheck::Refused => return Err(key_refused_error()),
        CreditsCheck::Unsure(failure) => return Err(failure),
    }
    let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    store_active_credential(&base_url, &key)
}

/// Removes the stored key of a server of the code CLI that signs out (lot
/// C6.4). The key itself lives on at Carpe Diem: replacing it there is the
/// person's (ADR-0050).
#[cfg(desktop)]
pub(crate) fn forget_headless() -> Result<(), AppError> {
    let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
    match keyring::Entry::new(KEYCHAIN_SERVICE, ACTIVE_CREDENTIAL)
        .and_then(|entry| entry.delete_credential())
    {
        Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
        Err(_) => Err(AppError::new(
            "carpe_diem_keychain",
            "Your system credential store is unavailable.",
        )),
    }
}

/// The one way a key that did not come from the person's own typing becomes
/// the active one: it must answer an authenticated `/credits` first, then the
/// URL, the key and its provenance are written as one keychain value, then the
/// engine restarts on it. Vault restores take this path; an issued device key
/// takes [`activate_issued_credential`], which makes the same check but cannot
/// afford to drop the key on a doubtful answer.
pub(crate) async fn activate_verified_credential(
    app: &AppHandle,
    base: &str,
    key: &str,
    meta: Option<&IssuedMeta>,
) -> Result<(), AppError> {
    let base_url = validate_base_url(base)?;
    let key = Redacted::new(normalize_api_key(key)?);
    require_carpe_diem_key(&key)?;
    match check_credits(&base_url, &key).await {
        CreditsCheck::Accepted => {}
        CreditsCheck::Refused => return Err(key_refused_error()),
        CreditsCheck::Unsure(failure) => return Err(failure),
    }
    store_and_restart(app, base_url, &key, meta)
}

/// A key Carpe Diem has just minted for this device. Unlike a restored one it
/// cannot be fetched again: it already counts against the account's daily
/// issuances and active keys, and minting it retired this device's previous
/// key. So only a clear refusal from `/credits` drops it; a network failure, a
/// server error or an unreadable answer stores it anyway, because the answer
/// that carried it came from Carpe Diem itself on the same connection.
pub(crate) async fn activate_issued_credential(
    app: &AppHandle,
    base: &str,
    key: &Redacted<String>,
    meta: &IssuedMeta,
) -> Result<(), AppError> {
    let base_url = validate_base_url(base)?;
    let key = Redacted::new(normalize_api_key(key.expose_str())?);
    require_carpe_diem_key(&key)?;
    match check_credits(&base_url, &key).await {
        CreditsCheck::Accepted => {}
        CreditsCheck::Refused => return Err(key_refused_error()),
        CreditsCheck::Unsure(failure) => {
            tracing::warn!(code = %failure.code, "issued key stored before /credits could confirm it");
        }
    }
    store_and_restart(app, base_url, &key, Some(meta))
}

fn require_carpe_diem_key(key: &Redacted<String>) -> Result<(), AppError> {
    if key.expose_str().starts_with("cdm_") {
        Ok(())
    } else {
        Err(AppError::new(
            "carpe_diem_verification_unsupported",
            "This vault requires a Carpe Diem key.",
        ))
    }
}

fn key_refused_error() -> AppError {
    AppError::new(
        "carpe_diem_key_invalid",
        "The service did not accept this key. Your previous key is unchanged.",
    )
}

fn store_and_restart(
    app: &AppHandle,
    base_url: String,
    key: &Redacted<String>,
    meta: Option<&IssuedMeta>,
) -> Result<(), AppError> {
    {
        let _guard = CREDENTIAL_LOCK.lock().unwrap_or_else(|p| p.into_inner());
        store_active_credential_with(&base_url, key, meta)?;
        replace_mirror(CarpeDiemSettings { base_url });
    }
    super::sidecar::on_settings_changed(app);
    Ok(())
}

/// What an authenticated `/credits` said about a key.
#[derive(Debug)]
pub(crate) enum CreditsCheck {
    /// It answered with a balance.
    Accepted,
    /// It refused the key outright (401 or 403): revoked, unknown, or the
    /// account behind it is closed.
    Refused,
    /// No verdict either way: the network, a server error, or an answer
    /// that does not read. Carries the words for the caller that must stop.
    Unsure(AppError),
}

pub(crate) async fn check_credits(base_url: &str, key: &Redacted<String>) -> CreditsCheck {
    let unreachable = || {
        AppError::new(
            "carpe_diem_credits_unreachable",
            "Your connection could not be verified.",
        )
    };
    let invalid_answer = || {
        AppError::new(
            "carpe_diem_credits_failed",
            "The service did not return a valid credits response.",
        )
    };
    let Ok(client) = crate::http_client::credentialed(TEST_TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .build()
    else {
        return CreditsCheck::Unsure(unreachable());
    };
    let Ok(mut response) = client
        .get(format!("{}/credits", catalog_base_url_of(base_url)))
        .bearer_auth(key.expose_str())
        .send()
        .await
    else {
        return CreditsCheck::Unsure(unreachable());
    };
    let status = response.status().as_u16();
    if matches!(status, 401 | 403) {
        return CreditsCheck::Refused;
    }
    if !response.status().is_success() {
        return CreditsCheck::Unsure(key_refused_error());
    }
    let mut bytes = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                if bytes.len() + chunk.len() > 65_536 {
                    return CreditsCheck::Unsure(AppError::new(
                        "carpe_diem_credits_failed",
                        "The credits response was too large.",
                    ));
                }
                bytes.extend_from_slice(&chunk);
            }
            Ok(None) => break,
            Err(_) => return CreditsCheck::Unsure(unreachable()),
        }
    }
    let readable = serde_json::from_slice::<serde_json::Value>(&bytes)
        .ok()
        .and_then(|body| {
            body.get("availableCredits")
                .and_then(serde_json::Value::as_f64)
        })
        .is_some();
    if readable {
        CreditsCheck::Accepted
    } else {
        CreditsCheck::Unsure(invalid_answer())
    }
}

#[cfg(test)]
mod tests {
    /// One canned HTTP answer per connection, on a loopback port.
    async fn answering(status: u16, body: &'static str) -> String {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/v1", listener.local_addr().unwrap());
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut head = [0_u8; 4096];
                let _ = socket.read(&mut head).await;
                let reply = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = socket.write_all(reply.as_bytes()).await;
            }
        });
        base
    }

    /// Only a refusal of the key itself may drop a key Carpe Diem just
    /// minted; everything else is "no verdict" (a local operator answers
    /// `/credits` with 503, a phone loses the network mid-answer).
    #[tokio::test]
    async fn credits_say_refused_only_for_a_refusal_of_the_key() {
        use super::{check_credits, CreditsCheck};
        let key = crate::redacted::Redacted::new("cdm_test".to_string());
        let verdict = |base: String| {
            let key = key.clone();
            async move { check_credits(&base, &key).await }
        };
        assert!(matches!(
            verdict(answering(200, r#"{"availableCredits":12.5}"#).await).await,
            CreditsCheck::Accepted
        ));
        for refused in [401, 403] {
            assert!(matches!(
                verdict(answering(refused, r#"{"code":"AUTH_REQUIRED"}"#).await).await,
                CreditsCheck::Refused
            ));
        }
        for (status, body) in [
            (503, "{}"),
            (500, "{}"),
            (429, "{}"),
            (200, "not json"),
            (200, "{}"),
        ] {
            assert!(
                matches!(
                    verdict(answering(status, body).await).await,
                    CreditsCheck::Unsure(_)
                ),
                "{status} {body}"
            );
        }
        // Nobody listening.
        let closed = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}/v1", listener.local_addr().unwrap())
        };
        assert!(matches!(verdict(closed).await, CreditsCheck::Unsure(_)));
    }

    #[test]
    fn only_an_issued_credential_carries_provenance() {
        let issued = r#"{"base_url":"https://x.test/v1","api_key":"cdm_a","origin":"issued","key_id":"k-1"}"#;
        assert_eq!(
            super::decode_issued_meta(issued),
            Some(super::IssuedMeta {
                key_id: "k-1".into()
            })
        );
        // A pasted key, a cleared tombstone, and a malformed id carry none.
        for other in [
            r#"{"base_url":"https://x.test/v1","api_key":"cdm_a"}"#,
            r#"{"base_url":"https://x.test/v1","api_key":"","origin":"issued","key_id":"k-1"}"#,
            r#"{"base_url":"https://x.test/v1","api_key":"cdm_a","origin":"issued","key_id":""}"#,
            r#"{"base_url":"https://x.test/v1","api_key":"cdm_a","origin":"pasted","key_id":"k"}"#,
        ] {
            assert_eq!(super::decode_issued_meta(other), None, "{other}");
        }
        // The provenance rides along without breaking the existing decoder.
        let decoded = super::decode_active_credential(Ok(issued.to_string()))
            .unwrap()
            .unwrap();
        assert_eq!(decoded.0, "https://x.test/v1");
        assert_eq!(decoded.1.expose_str(), "cdm_a");
    }

    #[test]
    fn top_up_lands_on_the_account_sites_top_up_tab() {
        assert_eq!(
            super::top_up_url("https://subrosa.furetier.com"),
            "https://subrosa.furetier.com/account/top-up"
        );
        assert_eq!(
            super::top_up_url("https://example.org/"),
            "https://example.org/account/top-up"
        );
    }

    #[test]
    #[cfg(debug_assertions)]
    fn debug_override_keeps_the_atomic_destination_and_fails_closed() {
        let pair = override_active_credential(
            Ok(Some((
                "https://configured.example/v1".into(),
                Redacted::new("stored".into()),
            ))),
            Some("test-key".into()),
        )
        .unwrap()
        .unwrap();
        assert_eq!(pair.0, "https://configured.example/v1");
        assert_eq!(pair.1.expose_str(), "test-key");
        assert!(
            override_active_credential(Err(credential_error()), Some("test-key".into())).is_err()
        );
    }

    #[test]
    fn credential_store_errors_and_corruption_never_read_legacy_secret() {
        for active in [
            decode_active_credential(Err(keyring::Error::NoEntry)),
            decode_active_credential(Ok("invalid json".into())),
            decode_active_credential(Ok(r#"{"base_url":"https://new.example/v1"}"#.into())),
            Err(credential_error()),
        ]
        .into_iter()
        .enumerate()
        {
            let read = std::cell::Cell::new(false);
            let result = credential_snapshot(active.1, || {
                read.set(true);
                Some((
                    "https://legacy.example/v1".into(),
                    Redacted::new("legacy-secret".into()),
                ))
            });
            assert_eq!(read.get(), active.0 == 0);
            assert_eq!(result.is_some(), active.0 == 0);
        }
    }

    #[test]
    fn paired_credentials_and_clear_tombstone_do_not_resurrect_legacy() {
        for key in ["new-secret", ""] {
            let raw =
                serde_json::json!({"base_url":"https://new.example/v1","api_key":key}).to_string();
            let result =
                credential_snapshot(decode_active_credential(Ok(raw)), || panic!("legacy read"));
            if key.is_empty() {
                assert!(result.is_none());
            } else {
                let (base, key) = result.unwrap();
                assert_eq!(base, "https://new.example/v1");
                assert_eq!(key.expose_str(), "new-secret");
            }
        }
    }

    use super::*;

    /// The key rides on every request to this base, so the scheme is not a
    /// preference. Loopback is the one exemption, and it has to survive every
    /// spelling of "this machine" without accepting anything that merely looks
    /// like one.
    #[test]
    fn a_base_url_over_http_is_refused_unless_it_is_loopback() {
        for allowed in [
            "http://127.0.0.1:8080/v1",
            "http://localhost:3000/v1",
            "http://LocalHost/v1",
            "http://[::1]:9000/v1",
            "http://127.2.3.4/v1",
            "https://carpe-diem.xyz/v1",
            "https://example.internal:8443/v1",
        ] {
            assert!(
                validate_base_url(allowed).is_ok(),
                "should accept {allowed}"
            );
        }

        for refused in [
            "http://carpe-diem.xyz/v1",
            "http://example.com",
            "http://127.0.0.1.evil.com/v1",
            "http://localhost.attacker.net/v1",
            "http://notlocalhost/v1",
            "http://10.0.0.5/v1",
            "http://[::ffff:127.0.0.1]/v1",
        ] {
            let error = validate_base_url(refused).expect_err(&format!("should refuse {refused}"));
            assert_eq!(error.code, "carpe_diem_base_url_insecure", "for {refused}");
        }
    }

    #[test]
    fn a_base_url_still_has_to_be_a_url_at_all() {
        for refused in [
            "",
            "   ",
            "ftp://example.com",
            "example.com",
            "https://",
            "http://",
        ] {
            assert!(
                validate_base_url(refused).is_err(),
                "should refuse {refused:?}"
            );
        }
    }

    #[test]
    fn suggest_switch_proposes_the_funded_rail_only_when_active_is_empty() {
        // Active prepaid empty, credits pool funded → propose credits (the trap).
        assert_eq!(suggest_switch("prepaid", 0.0, 10.0), Some("credits"));
        // Active credits empty, prepaid funded → propose prepaid.
        assert!(suggest_switch("credits", 0.0, 0.0).is_none());
        assert_eq!(suggest_switch("credits", 4.6, 0.0), Some("prepaid"));
        // Active rail can pay → no proposal.
        assert_eq!(suggest_switch("prepaid", 5.0, 10.0), None);
        // Both empty → nothing to propose.
        assert_eq!(suggest_switch("prepaid", 0.0, 0.0), None);
    }

    #[test]
    fn effective_rail_resolves_auto_to_prepaid_only_when_an_account_exists() {
        assert_eq!(effective_rail("auto", true), "prepaid");
        assert_eq!(effective_rail("auto", false), "credits");
        assert_eq!(effective_rail("credits", true), "credits");
        assert_eq!(effective_rail("prepaid", false), "prepaid");
        // Unknown value degrades like "auto".
        assert_eq!(effective_rail("weird", true), "prepaid");
    }

    #[test]
    fn parse_decimal_reads_string_and_number_usdc_amounts() {
        // Carpe Diem returns on-chain balances as 6-decimal strings.
        assert_eq!(
            parse_decimal(Some(&serde_json::json!("4.642904"))),
            Some(4.642904)
        );
        assert_eq!(parse_decimal(Some(&serde_json::json!("0"))), Some(0.0));
        // Tolerate a bare number too.
        assert_eq!(parse_decimal(Some(&serde_json::json!(1.5))), Some(1.5));
        // Junk / missing → None (never a silent 0).
        assert_eq!(parse_decimal(Some(&serde_json::json!("abc"))), None);
        assert_eq!(parse_decimal(None), None);
    }

    #[test]
    fn validate_base_url_trims_and_requires_scheme() {
        assert_eq!(
            validate_base_url("  https://carpe-diem.xyz/api/operator/v1/  ").unwrap(),
            "https://carpe-diem.xyz/api/operator/v1"
        );
        assert!(validate_base_url("carpe-diem.xyz").is_err());
        assert!(validate_base_url("   ").is_err());
        assert!(
            validate_base_url("http://").is_err(),
            "scheme-only has no host"
        );
        assert!(
            validate_base_url("https://a b/c").is_err(),
            "whitespace rejected"
        );
    }

    #[test]
    fn normalize_api_key_rejects_empty_and_control_chars() {
        assert_eq!(normalize_api_key("  cdm_abc  ").unwrap(), "cdm_abc");
        assert!(normalize_api_key("").is_err());
        assert!(normalize_api_key("cdm_\nabc").is_err());
    }

    #[test]
    fn settings_default_uses_carpe_diem_base_url() {
        assert_eq!(
            CarpeDiemSettings::default().base_url,
            branding::CARPE_DIEM_DEFAULT_BASE_URL
        );
    }

    #[test]
    fn catalog_and_operator_root_derive_the_v1_rail_from_router() {
        // `/router` → `/v1` for catalog/billing (absent from the router rail).
        assert_eq!(
            catalog_base_url_of("https://carpe-diem.xyz/api/operator/router"),
            "https://carpe-diem.xyz/api/operator/v1"
        );
        assert_eq!(
            operator_root_of("https://carpe-diem.xyz/api/operator/router/"),
            "https://carpe-diem.xyz/api/operator"
        );
        // A `/v1` base (existing installs) is unchanged; operator root strips it.
        assert_eq!(
            catalog_base_url_of("https://carpe-diem.xyz/api/operator/v1"),
            "https://carpe-diem.xyz/api/operator/v1"
        );
        assert_eq!(
            operator_root_of("https://carpe-diem.xyz/api/operator/v1"),
            "https://carpe-diem.xyz/api/operator"
        );
        // A Venice-direct base has no `/router` rail → catalog unchanged.
        assert_eq!(
            catalog_base_url_of("https://api.venice.ai/api/v1"),
            "https://api.venice.ai/api/v1"
        );
        // The default base URL resolves to the standard `/v1` endpoint.
        assert_eq!(
            default_catalog_base_url(),
            "https://carpe-diem.xyz/api/operator/v1"
        );
    }

    #[test]
    fn first_multiplier_prefers_models_then_fixed_cost() {
        let pricing = serde_json::json!({
            "models": [
                { "id": "no-multiplier" },
                { "id": "glm", "multiplier": 0.42 }
            ],
            "fixedCost": [{ "id": "z-image", "multiplier": 0.5 }]
        });
        assert_eq!(first_multiplier(&pricing), Some(0.42));

        let fixed_only = serde_json::json!({
            "models": [],
            "fixedCost": [{ "id": "z-image", "multiplier": 0.5 }]
        });
        assert_eq!(first_multiplier(&fixed_only), Some(0.5));

        assert_eq!(first_multiplier(&serde_json::json!({})), None);
    }

    #[test]
    fn venice_available_credits_sums_usd_and_diem_at_cent_rate() {
        let both = serde_json::json!({
            "data": { "balances": { "USD": 50.25, "DIEM": 100.0 } }
        });
        assert_eq!(venice_available_credits(&both), Some(15_025.0));

        // DIEM is null when the account isn't staking.
        let usd_only = serde_json::json!({
            "data": { "balances": { "USD": 4.75, "DIEM": null } }
        });
        assert_eq!(venice_available_credits(&usd_only), Some(475.0));

        // A response without any recognizable bucket is malformed, not zero.
        assert_eq!(
            venice_available_credits(&serde_json::json!({ "data": { "balances": {} } })),
            None
        );
        assert_eq!(venice_available_credits(&serde_json::json!({})), None);
    }

    #[test]
    fn load_from_disk_falls_back_to_default_when_missing() {
        let missing = PathBuf::from("/nonexistent/carpe-diem.json");
        assert_eq!(
            load_from_disk(Some(&missing)).base_url,
            branding::CARPE_DIEM_DEFAULT_BASE_URL
        );
    }
}
