# Sub Rosa accounts and synchronization contract

Protocol v1, implemented 14 September 2026. The service is the `subrosa-cloud/` Rust workspace; it is separate from the authenticated loopback sidecar and does not proxy Carpe Diem inference. Endpoint schemas are in [`subrosa-cloud/openapi.json`](../subrosa-cloud/openapi.json), deployment and restore procedures in its [README](../subrosa-cloud/README.md).

JSON field names are snake_case. Successful JSON responses are `{ "data": T }`; failures are `{ "error": { "code": string, "message": string } }`. Redirects and encrypted blob downloads are the explicit non-JSON exceptions. Do not log secrets, cookies, Authorization headers, request bodies or OIDC query strings. Account ownership is always derived from a live session, never from a caller-supplied account ID.

## Identity and browser sessions

| Method and route | Contract |
| --- | --- |
| `GET /auth/login?intent=signin\|signup&return_to=/account` | Starts external OIDC. Allowed return paths: `/account`, `/account/`, `/account/devices`, `/account/library`, `/account/provider`, `/account/security`, `/account/top-up`, `/account/usage`, `/app` (the web client), and `/account/devices/verify?code=XXXXXXXX` with a valid device code. No external return URLs. `signin` and `signup` share the configured identity provider; account creation/passkey UX belongs to it. |
| `GET /auth/callback?state=...&code=...` | Consumes a ten-minute login attempt bound to its browser cookie; verifies code, S256 PKCE, signed ID token, exact issuer/audience, nonce, verified email and fresh `auth_time`. Maps `(issuer, subject)` to an internal UUID, never merges by email. Returns a 303 redirect with browser cookies. |
| `POST /auth/logout` | Invalidates the current session. Native logout also revokes its refresh family. Clears browser cookies when present. |
| `GET /api/v1/me` | `{ id, email, created_at }`. Dates are RFC3339. |
| `DELETE /api/v1/me` | Requires authentication within five minutes. Persists independent signed deletion intent before deleting account rows, authorizations, sessions and encrypted-data references. Blob removal is a durable retry queue. Returns `{ deleted: true }` only after database erasure commits. |
| `GET /api/v1/devices` | Array of `{ id, name, created_at, last_seen_at, revoked_at, renewed_at, renew_count, kind }`. `kind` is `native` for an app and `browser` for a browser admitted as a device (ADR-0096). |
| `POST /api/v1/browser-devices` | Browser session and CSRF, authenticated within five minutes (`403 recent_auth_required`), 5 per minute per account. Header `subrosa-device-proof` signed by the new non-extractable P-256 device key, carrying its public `jwk` and bound to the body (`ath`, see Browser device proof). Body `{ name, admission }` where `admission` is exactly one of `{ pairing_request_id }` (a pairing request this browser session created and a live app approved within five minutes; consumed) or `{ recovery_proof }` (base64url of the 32 bytes derived from the recovery key, compared with the vault's `admission_verifier`). Otherwise `403 admission_required`. At most ten live browser devices (`403 forbidden`). Returns the device. See ADR-0096. |
| `POST /api/v1/browser-devices/renounce` | Browser session and CSRF plus the device's proof, bound to the body as sent (`{}`). No step-up. Revokes the browser device and queues its Carpe Diem revocation (`signed_out`). |
| `POST /api/v1/devices/{id}/name` | Renames a device you own. A browser session and CSRF, but no step-up: a label change alters nothing the device may do, and a name you cannot correct is how the list became unreadable. `{ name }`, at most 80 characters, no control characters. |
| `DELETE /api/v1/devices/{id}` | Requires authentication within five minutes. Revokes the device's sessions/refresh families and pairing requests, and queues the revocation of any Carpe Diem device key it obtained (ADR-0069). Returns `{ revoked: true }`. Past downloaded data and a provider key the person pasted cannot be remotely erased. |
| `GET /api/v1/security-events` | Browser or native session, read-only, honours `x-subrosa-account-id` like every account route. The account's security history, newest first: at most 200 events from the last 90 days, as an array of `{ id, kind, occurred_at, device_name }`. `device_name` is the device label at the time of the event, or `null` when no device was involved. See below. |

The server uses confidential-client OIDC, exact registered callback, `client_secret_basic`, `openid email`, PKCE S256 and `max_age=0`. ID tokens must use RS256 or ES256 with a matching trusted discovery JWKS key. The OIDC client secret exists only at the service. Existing identity-provider passkeys remain valid for its OIDC sign-in; new Sub Rosa passkeys belong to the account origin and must be enrolled separately. Neither decrypts the vault.

### Security history

`security_events` is append-only. Each row is written in the transaction of the action it describes, so the action and its line commit together, and maintenance deletes rows older than 90 days. An account deletion removes its history with it. Rows hold a kind, a time and, when a device was involved, a copy of that device's label. They never hold a network address, a user agent or a location. The kinds, and where each is written:

| Kind | Written by |
| --- | --- |
| `signed_in` | A browser session through OIDC (`/auth/callback`). |
| `signed_in_passkey` | A browser session through a first-party passkey. |
| `signed_out` | `POST /auth/logout`, with the device label for a native session. |
| `device_added`, `device_signed_in` | A device exchange that creates a device row, or reuses one proven by its secret. |
| `device_renamed`, `device_revoked` | `POST /api/v1/devices/{id}/name`, `DELETE /api/v1/devices/{id}`. |
| `device_signed_out` | `POST /api/v1/session/renounce`. |
| `refresh_reuse_blocked` | A consumed refresh token presented again, which revokes its family. |
| `pairing_approved` | `POST /api/v1/pairing/{id}/approve`, with the approving device's label (none for a browser). |
| `passkey_added`, `passkey_removed` | Passkey registration and removal. |
| `vault_created`, `vault_updated` | `PUT /api/v1/vault` at version 0, then at any later version (a new recovery key). |
| `carpe_diem_key_requested` | `POST /api/v1/carpe-diem/assertion`, written before the assertion is signed; a failed write refuses the assertion. |
| `carpe_diem_key_revoked` | The first time Carpe Diem acknowledges a device key revocation, for an account that still exists. |
| `sessions_reset` | `restore-sanitize`, once per account. |

Refreshes, renewals and journal writes are deliberately not recorded. Refreshes and journal writes happen every few minutes and would bury the lines a person needs to see, and a renewal war from a cloned device secret is already visible through `renewed_at` and `renew_count` in the device list.

## First-party passkeys

The relying-party ID is the host of `public_url`, `subrosa.furetier.com` in production. The website serves `/.well-known/apple-app-site-association` and `/.well-known/assetlinks.json` as JSON without the SPA fallback. The Apple Team ID and bundle ID are `H6N5V777LL.xyz.carpediem.subrosa`; the Android package is `xyz.carpediem.subrosa`. The direct Android release certificate SHA-256 is `13:B7:E7:F8:0D:99:67:A0:02:53:C9:23:0F:89:54:B4:39:12:B2:BE:81:7D:9B:B9:F5:F7:B5:18:AD:D6:DC:49`. An additional Play App Signing certificate needs its own assetlinks entry and allowed native origin.

| Method and route | Contract |
| --- | --- |
| `GET /api/v1/passkeys` | Current account's credential IDs and creation/last-use times. |
| `POST /api/v1/passkeys` | Recent browser session + CSRF. Starts discoverable, user-verified registration and returns `{ attempt_id, options }`. |
| `POST /api/v1/passkeys/register/finish` | Same account and same browser session, `{ attempt_id, credential }`. Stores the verified public credential under the internal account UUID. |
| `POST /api/v1/passkeys/authenticate/start` | No session. Returns a one-use discoverable challenge. |
| `POST /api/v1/passkeys/authenticate/finish` | Exact browser Origin, `{ attempt_id, credential }`. Verifies the assertion and issues the ordinary browser cookies for the credential's account. |
| `POST /api/v1/passkeys/native/start` | `{ request_id, verifier }` for a pending native PKCE request. Returns `{ attempt_id, options }`; the verifier hash must match that request. |
| `POST /api/v1/passkeys/native/finish` | `{ attempt_id, credential }`. Verifies the assertion and returns `{ request_id, return_code }` for that same request. The app still calls the ordinary device exchange with its verifier. |
| `DELETE /api/v1/passkeys/{id}` | Recent browser session + CSRF. Removes only a credential of that account. |

Challenge rows expire after five minutes and are consumed even when verification fails. Registration binds the attempt to the current browser token and account ID. A native assertion cannot directly mint a token or cookie. The service accepts the account HTTPS origin and only configured `android:apk-key-hash` origins matching published signing certificates. A passkey proves identity, not possession of the vault key; the receiving device still pairs or uses the recovery secret. See [ADR-0062](adr/0062-passkeys-belong-to-the-account-origin.md).

Browser sessions last twelve hours. Production session cookie: `__Host-subrosa_session`, `Secure`, `HttpOnly`, `Path=/`, `SameSite=Lax`, no Domain attribute. The readable host-only `subrosa_csrf` cookie is bound to that session token. Every authenticated browser mutation must include the exact configured `Origin` and an `x-csrf-token` header equal to both its cookie and the server's derived value. A token for native bearer authentication cannot authenticate as a browser cookie or vice versa. No durable browser bearer token belongs in localStorage.

Authenticated routes accept an optional `x-subrosa-account-id: UUID` context assertion. After deriving identity from the real cookie/bearer session, the service compares that account with the assertion and rejects a mismatch with **409 `account_mismatch`**, before returning or mutating account data. The header never grants access or selects a tenant. The website sends the account associated with its unlocked vault on every authenticated request: another tab changing the shared session cookie must not cause this tab to encrypt under account A's key and upload into account B. A mismatch locks the client vault and requires an explicit account refresh/unlock. Native clients may omit the header for compatibility; when present it is enforced for bearer sessions too. Malformed or duplicate account assertions fail closed.

HTTP is permitted only with explicit development configuration and loopback origins. Development cookie names omit the `__Host-` prefix. The website proxies `/auth` and `/api` on its own origin; credentialed wildcard CORS is not supported.

## Native authorization and rotating refresh tokens

| Method and route | Request | Response data |
| --- | --- | --- |
| `POST /api/v1/device-login` | `{ challenge, device_name }`, optionally `native: true` and `{ device_id, device_secret }` | Code flow: `{ request_id, verification_uri, user_code, expires_at, interval_seconds }`. Native: `{ request_id, start_url, expires_at }` |
| `GET /auth/native/start?request=…` | The opaque handle from `start_url`; no session | 303 to the identity provider, flow cookie for 600 seconds |
| `POST /api/v1/device-login/approve` | Browser session + CSRF, `{ user_code }` | `{ approved: true }` |
| `POST /api/v1/device-login/exchange` | `{ request_id, verifier }`, plus `return_code` for a native request | Token bundle below, or `authorization_pending` / `slow_down` |
| `POST /api/v1/session/refresh` | `{ refresh_token }`; does not use cookies | Rotated token bundle below |
| `POST /api/v1/session/renew` | `{ device_id, device_secret }`; no cookie and no bearer | Token bundle below, without `device_secret` |
| `POST /api/v1/session/renounce` | `{ device_id, device_secret }` | `{ revoked: true }` |

A token bundle is `{ access_token, refresh_token, expires_at, refresh_expires_at, device_id, account }`, where `account` has the `/me` shape. An exchange also returns `device_secret`, the 256-bit proof a device renews with; a refresh and a renewal do not, because it is never rotated. Tokens are independent, opaque, random 256-bit values; PostgreSQL stores only SHA-256 hashes. Access lifetime is fifteen minutes. Refresh families expire absolutely after thirty days; rotation does not extend that deadline or make authentication recent again.

The native client generates a random verifier, 43 to 128 RFC7636 characters, and submits `challenge = base64url_without_padding(SHA256(verifier))`. Requests last ten minutes and have a forty-bit human code. Poll interval is five seconds. Approval is an explicit POST from a recently authenticated browser, never an automatic side effect of opening the verification URL. Device exchange checks the verifier in constant time and consumes the request once. Ten failed exchanges consume the request.

A native request has no user code and is approved instead by the OIDC callback that its own start link began ([ADR-0055](adr/0055-a-native-sign-in-comes-back-through-a-deep-link.md)). Which flow a callback finishes is read from the row its single-use `state` consumes, never from anything the caller supplied. The callback creates a 256-bit return code, sets no session cookie, and redirects to `{public_url}/account/devices/return#c=…&r=…`, so the code reaches neither the service nor a `Referer`. The page there opens `subrosa://auth/callback?request=…&code=…`; the scheme and the page are constants, and the service accepts no destination parameter. The exchange requires the return code for a request that has one and refuses it for a request that does not: the verifier proves which app started the sign-in and the return code proves which machine finished it, and one half alone is worth nothing.

Refresh consumes its token once and stores the next hash in the same transaction. The server retains consumed hashes until the family expires. Reusing any consumed refresh token, including concurrent duplicates, revokes the entire family and every issued access generation. Clients serialize refresh, renew within two minutes of access expiry and atomically replace the complete bundle in the OS keyring. A lost refresh response requires a device renewal, and a browser only when the device holds no secret; do not blindly retry the old token.

A device authorisation does not expire. Refresh families still expire absolutely after thirty days, and a device past that deadline renews with its secret instead of returning to a browser. A renewal revokes the device's previous family, mints one new family, and inherits `devices.authenticated_at` from the device's original admission, so it never satisfies the five minute step-up that guards device revocation, account deletion and device-login approval. The secret is never rotated; `renewed_at` and `renew_count` are returned by `GET /api/v1/devices` so a cloned secret is visible as renewals nobody made. Revoking a device clears its secret, and so does the post-restore invalidation, so a restored database leaves no device able to readmit itself. An exchange may name an existing device with its secret and reuse that row rather than creating another. Invalid, expired or revoked sessions return 401. Revocation is checked in PostgreSQL on every request.

## Encrypted journal

`POST /api/v1/sync` accepts:

```json
{
  "operations": [{
    "operation_id": "UUID",
    "object_id": "UUID",
    "parent_revision": null,
    "resolved_revisions": [],
    "kind": "note",
    "ciphertext": "opaque encrypted envelope string",
    "deleted": false
  }]
}
```

`resolved_revisions` is optional and defaults to `[]`. A push has 1 to 100 operations, at most four MiB of ciphertext in total and at most one MiB of ciphertext per operation. Unknown kinds, invalid UUIDs or more than 64 resolution acknowledgements are rejected. Kinds are `note`, `folder`, `transcript`, `memory`, `conversation`, `settings`, `usage`, `artifact`, `tombstone`, `errand`; `kind` is a routing class, never a title. `errand` is the one kind whose object is an instruction rather than a record: one device asking another of the same account to fetch a link ([ADR 0054](adr/0054-an-errand-runs-on-the-device-that-has-the-means.md)). It is opaque here like every other kind, the service never runs it, and the device it names ignores it unless that machine's owner switched errands on. An errand whose address is `subrosa://assignment/<id>` asks that device to run one of the account's assignments now ([ADR 0091](adr/0091-assignments-run-where-an-app-is-open-on-the-apps-own-clock.md)); it travels like any other errand. A connector call a browser tab asks one of the person's apps to make travels as an errand of its own table, its answer written back into the same object ([ADR 0107](adr/0107-a-connector-a-tab-cannot-reach-is-an-errand-to-an-open-app.md)); the service carries it like the others and never makes the call.

The result is `{ results: [{ operation_id, revision, sequence, conflict }] }`. The server assigns a revision UUID and per-account monotonic sequence. The entire batch is atomic. An identical retry of `(account, operation_id)` returns its original result; changing its authenticated body/ciphertext under that ID returns 409. Freeze the encrypted payload, nonce, parent and operation ID durably before first transmission.

Parents and explicit `resolved_revisions` must belong to this account and object. An operation retires only its parent and explicitly acknowledged revisions. A stale edit creates a sibling head; it never overwrites another head. `conflict` is true if any current head was not acknowledged. A user-approved resolution acknowledges all heads they actually reviewed; an unseen concurrent head survives. An omitted/empty resolution array preserves the original operation-hash serialization for retries from earlier clients.

Native clients may merge note siblings with one authenticated common ancestor when row fields and edited-content lines change independently. They append a new encrypted resolution revision; they never rewrite an accepted revision. Overlapping edits and missing ancestors stay visible for review. A deletion is applied locally like the device's own delete when nothing of the object or its children is unsent, no child was revised after it, and it is at least as recent as the local head: it is the head, its parent is the head, it acknowledged the head, or it was minted after it ([ADR 0072](adr/0072-a-clean-remote-deletion-is-applied-not-reviewed.md), [ADR 0108](adr/0108-a-later-deletion-wins-and-what-it-took-can-be-restored.md)); any other deletion stays visible for review. A native client receives before it sends, so a tombstone it seals names the head the service holds and every sibling the device has a card for in `resolved_revisions`. Accepting a deletion whose tombstone is already the local head sends nothing: the service holds that head alone, and a second tombstone would only hand every other device a new review. A note or memory a deletion took is listed on the device from its journal for thirty days and restored as a live child of the tombstone. A revision a client cannot read (a table or column a newer build wrote) is kept unapplied and set aside; the client's cursor still advances, and a later revision whose parent waits waits with it. This changes no service request or response shape.

`GET /api/v1/sync?after=0&limit=100&kind=settings` returns:

```json
{
  "changes": [{
    "sequence": 1,
    "operation_id": "UUID",
    "object_id": "UUID",
    "revision": "UUID",
    "parent_revision": null,
    "resolved_revisions": [],
    "kind": "settings",
    "ciphertext": "opaque encrypted envelope string",
    "deleted": false,
    "device_id": null
  }],
  "cursor": 1,
  "has_more": false
}
```

`heads` is optional (11 October 2026, [ADR 0109](adr/0109-changes-arrive-by-waiting-not-polling.md)): `heads=1` returns only the current head of each object, plus the direct parent of each head of an object with several heads and the direct parent of each tombstone head, in sequence order, and a completed scan advances to the watermark like a filtered one; a library that has received nothing yet asks for it. `kind` is optional and allowlisted. `limit` ranges from 1 to 500. Each page is also capped below eight MiB of actual serialized JSON, including escaping. The database streams rows rather than buffering a matching corpus. Count/byte-limited pages advance only through delivered changes. A completed filtered scan advances to the account watermark in the same repeatable-read snapshot; concurrent commits are observed next time. Maintain an independent cursor **per filter**. Do not reuse a settings-only cursor for notes. A cursor beyond the current account watermark is invalid.

`GET /api/v1/sync/wait?after=N` (11 October 2026, [ADR 0109](adr/0109-changes-arrive-by-waiting-not-polling.md)) holds until the account's sequence passes `N`, then answers `{ "changed": true }`; otherwise `{ "changed": false }` after twenty seconds. `after` above the watermark is `400 invalid_request`. It is authenticated like `GET /api/v1/sync`, rate-limited like every route, and counted outside the request slots, under a cap of 256 held waits service-wide (`429 slow_down` past it). A client that receives `404` from it polls instead.

Clients authenticate decrypted metadata before committing an inbound revision. Commit inbox rows and cursor together; a transient apply failure stays durable for replay. Outbound local edits and their outbox row commit together. Tombstones and revision history remain retained and count toward the quota; no implicit expiration can strand an offline device. Journal compaction and a negotiated minimum retained cursor are not part of v1.

## Vault and cryptographic envelope v1

`GET /api/v1/vault` returns `{ version, envelope }` or 404. `PUT /api/v1/vault` accepts `{ expected_version, envelope }`, optionally `admission_verifier`, and returns `{ version }`. The verifier is base64url SHA-256 of `HKDF-SHA256(recovery secret, salt = empty, info = "subrosa:admission:v1:{account_uuid}", 32 bytes)`, the value that later admits a browser as a device (ADR-0096); it belongs to the recovery key that sealed this envelope, an envelope written without one clears it, and sending one with `expected_version` above 0 requires an authentication within five minutes. First creation requires `expected_version: 0`; subsequent versions compare-and-swap, returning 409 on mismatch. `envelope` is a **nonempty string**, bounded to 256 KiB serialized JSON, not an embedded object.

The string contains a strict envelope:

```json
{ "v": 1, "nonce": "base64url", "ciphertext": "base64url" }
```

Native Rust AES-256-GCM and browser WebCrypto AES-GCM use a uniformly random 32-byte key, a fresh random 12-byte nonce and a 128-bit authentication tag appended to ciphertext. Nonce, ciphertext, keys and digests use URL-safe base64 **without padding**. The envelope parser rejects unknown fields, unsupported versions and incorrect nonce/key lengths. Never derive a key directly from a human password. The recovery secret is separately generated 256-bit randomness.

Associated data is the exact UTF-8 string:

| Context | Associated data |
| --- | --- |
| Vault, encrypted under the recovery secret | `subrosa:vault:v1:{account_uuid}` |
| Synced object, encrypted under the vault key | `subrosa:object:v1:{account_uuid}:{kind}:{object_uuid}` |
| File chunk, encrypted under the vault key | `subrosa:blob:v1:{account_uuid}:{blob_uuid}` |
| Pairing envelope, encrypted under transfer secret | `subrosa:pairing:v1:{account_uuid}:{request_uuid}` |
| Share piece, encrypted under a key generated for that share | `subrosa:share:v1:{share_uuid}:{position}` |

A share context names no account, and that is deliberate. Its key is generated for one share and travels in a URL fragment, so there is no account for a reader to learn and nothing to confuse with another share: a different identifier or a different position fails to authenticate. Position 0 is the sealed head, which names every other piece and carries its digest.

The decrypted recovery-vault and pairing bodies are `{ "v": 1, "key": "base64url_vault_key" }`. Recovery and admission are independent of login. The service receives neither recovery nor vault keys. The current v1 uses the vault key with separate authenticated contexts; it does not claim independently rotated content/provider/statistics subkeys or forward secrecy after revocation.

An object body contains `{ v: 1, operation_id, parent_revision, deleted, resolved_revisions?, ...payload }`. The client compares these fields against server metadata after AEAD verification. The server-generated revision is unavailable when encrypting a new operation, so it is deliberately not the AEAD identity; the authenticated operation ID is. Native row payloads use `{ table, row }` with an explicit table/column codec allowlist in [`account/sync.rs`](../src-tauri/src/account/sync.rs). A peer cannot send SQL identifiers or arbitrary local paths. Sensitive Carpe Diem settings use the reserved settings object `00000000-0000-4000-8000-000000000001`; they are still encrypted.

## Native assistant codec (21 September 2026)

Studio workflows and library blocks (`studio_workflows`, [ADR 0118](adr/0118-workflows-travel-as-definitions-never-as-runs.md)) use `settings` too, one object per workflow UUID, definition columns only.

Assistant definitions use the existing `settings` routing class; attached reference
rows and encrypted files use `artifact`. Custom conversations use `conversation`
with the authenticated body table `assistant_conversations`, containing the task
row and its `assistant_snapshot` (definition, permissions and copied references).
The snapshot is required for non-deleted objects. Received conversations are
completed history and never schedule a turn or a paid generation.

This distinct table name deliberately makes older native clients reject the object
before advancing their cursor. An optional field on `agent_tasks` would be silently
discarded by older clients, which also default unknown safety profiles to general
assistant permissions. Update all syncing clients when adopting assistants.

File manifests add native `source_kind: assistant`; names are confined UUID filenames
and files are capped at 20 MiB. An immutable conversation snapshot can own the file
dependency even after its library profile/reference is deleted. Paid media proposals
and execution claims remain local and are not synchronized. No service API or
routing-kind change is required. Local archives use format 2 to preserve the same
boundary; new clients still import format 1 archives.

Images of a note ([ADR 0171](adr/0171-a-note-image-is-a-file-the-notes-cite-by-content.md))
add the `note_assets` table (kind `artifact`: `id`, `file_name`, `format`, `bytes`,
`created_at`) and native `source_kind: note` manifests. `file_name` is a content id
(`<uuid>.<png|jpg|webp|gif>`), confined to the `note-assets` folder and capped at
25 MiB. A received deletion of a record never deletes the file; each device removes
a picture only when none of its own notes cites it. No service API or routing-kind
change is required; older clients park `note_assets` revisions as a sync issue.

## Physical device pairing

1. The requesting device creates a request UUID and a random 32-byte transfer secret. It persists its pending secret in the keyring before the first network request.
2. `POST /api/v1/pairing` with `{ request_id }` creates an account-bound five-minute request; at most five may be pending per account. Returns `{ request_id, expires_at }`.
3. The device displays a QR/manual transfer code: `srpair1.` followed by base64url UTF-8 JSON `{ request_id, account_id, secret }`. This complete code travels between the user's devices, **never through the relay service**. It is strictly size/UUID/key checked.
4. An unlocked trusted client validates the account in the transferred code and encrypts the vault-key body under its transfer secret with the pairing AAD above. `POST /api/v1/pairing/{id}/approve` sends only `{ envelope }`, capped at 16 KiB. A distinct same-account session/device may approve once.
5. `GET /api/v1/pairing/{id}` returns `{ envelope: null|string, expires_at }` only to the original browser session or requesting native device identity. Native access-token rotation retains that identity. Other accounts and other devices cannot read it.
6. The recipient decrypts and installs the key only after context/version validation, then `DELETE /api/v1/pairing/{id}` acknowledges. Losing that acknowledgement is harmless; the server entry expires and the recipient discards its transfer secret.

The transferred secret authenticates admission independently of the relay. A compromised relay cannot substitute an envelope encrypted with a secret it does not know. Revoking an account session does not retract a vault key or Carpe Diem credential already copied to a device.

## Encrypted files

`PUT /api/v1/blobs/{uuid}` accepts `application/octet-stream`, maximum 32 MiB, returning `{ id, bytes }`. IDs are immutable within an account. A same-size, same-digest retry succeeds; different bytes under the same ID return 409. `GET` returns owned ciphertext only, as `application/octet-stream` with attachment disposition. There are no public signed download URLs or plaintext filename parameters.

A push carries up to fifty operations from a native client (the service allows 100), sealed in one transaction and retried with the same operation ids; a refused batch is sent one operation at a time so the refused one is set aside. The native v1 file codec in [`account/files.rs`](../src-tauri/src/account/files.rs) uses one-MiB plaintext chunks and a two-GiB file limit. Each chunk is an encrypted envelope string encoded as UTF-8 bytes for blob upload. Its `{ id, bytes, sha256 }` manifest entry contains the **plaintext** byte length and base64url SHA-256 digest inside an encrypted `artifact` object. Manifests contain no persisted absolute path. They validate total lengths, duplicate chunk IDs and at most 2048 chunks. The receiving device authenticates/decrypts each chunk, verifies digest/length, persists progress and renames the staged file only after completion. Upload IDs and ciphertext are durable before PUT, so response-loss retries send identical bytes. Audio and Studio file formats/source kinds remain local codec allowlists; the service does not decode imported or generated files.

`DELETE /api/v1/blobs/{uuid}` releases one of the session's own chunks and returns `{ id, freed_bytes }`: its bytes leave the quota at once and the object joins the deletion queue the maintenance drain empties. A chunk a share holds is `409 conflict`; an unknown id is `404 not_found`. An id waiting in the deletion queue cannot be written again (`409`) until the drain has passed. `GET /api/v1/blobs` lists the session's chunks as `{ blobs: [{ id, bytes, created_at, shared }], has_more }`, a page at a time by id (`after`, `limit` 1 to 1000) or exactly the ones named (`ids`, comma-separated, at most 100). Clients decide what to release, because only they can read the manifests that name chunks (ADR-0110).

A chunk is stored in one of two envelopes. The text envelope is the JSON `{v:1,nonce,ciphertext}` of the vault section, as UTF-8 bytes. The binary envelope (ADR-0110) is `[0x02][nonce 12][ciphertext and tag]` under the same key and AAD. Readers tell them apart by the first byte (`{` or `0x02`). A client writes the binary envelope, and the compact copy of a recording (16 kHz mono WAV), only once every native device of the account that is not revoked announces version 1.91.0 or later (an app that sends no `X-Subrosa-Version` counts as older); chunks of such copies have UUID v5 ids derived from their manifest.

The service reserves quota through a committed blob intent before object storage I/O. An account lock protects upload/finalization against account deletion. A crash after PUT leaves a durable intent, so retry or erasure can locate the ciphertext. Default quota is five GiB across encrypted history, vault and blobs. Blobs stop `journal_reserve_bytes` (default 256 MiB) short of it and are refused as `413 storage_files_full`; the journal and the vault keep the whole quota (`413 quota_exceeded`). `GET /api/v1/me` adds an optional `storage: { used_bytes, quota_bytes, file_bytes, journal_reserve_bytes }`. A native app announces `X-Subrosa-Version: <major.minor.patch>` on every request; it is noted on the device and listed as `app_version` by `GET /api/v1/devices` (a missing or malformed value clears it). Storage/quota policy is operator-configured, not a financial billing API.

## Shares

A share publishes blobs the account already uploaded as one object anybody
holding the link may read. See [ADR 0053](adr/0053-a-share-is-a-dated-envelope-the-server-cannot-open.md).

| Method and route | Contract |
| --- | --- |
| `POST /api/v1/shares` | `{ id, expires_at, blob_ids }`. `expires_at` is mandatory and must fall between one minute and thirty days from now. One to 2049 blob ids, each owned by this account, each distinct, and none already claimed by another share: a repeat is `409 conflict`, an unknown or foreign id is `404 not_found`. At most 200 live shares per account. Returns `{ id, created_at, expires_at, blobs, bytes }`. |
| `GET /api/v1/shares` | The account's live shares, newest first. Nothing in a row says what was shared. |
| `DELETE /api/v1/shares/{id}` | Stops the service answering immediately. No step-up: revoking only ever takes something away. |
| `GET /api/v1/shares/{id}/preview` | **No session.** `{ v: 1, blobs, bytes, expires_at }` for a live share, `404 not_found` otherwise. Never a title, a file name or an account. |
| `GET /api/v1/shares/{id}/blobs/{position}` | **No session.** The sealed piece at that position, `application/octet-stream` with attachment disposition. Positions are resolved against this share, so no blob id can be named by a caller. |

These are the only two routes that answer without a session. The key that opens
what they return lives in the URL fragment and never reaches the service.

Expired and revoked shares are released by maintenance: their storage keys join
the durable deletion queue, their rows are removed, and their bytes are returned
to the account quota. A share's blobs are exclusive to it, so a share of a file
stores a second copy of that file rather than pointing at the library's.

## Publications (8 October 2026)

Public content, in the clear on purpose ([ADR 0097](adr/0097-a-publication-is-plaintext-the-service-renders-on-an-origin-of-its-own.md)).
Nothing here touches the journal, the vault or a share. Every route answers
`404` when the deployment has no `[publication]` section. Refusals name a rule:
`422 content_policy` with `error.rule` (see
[public-content-rules.md](public-content-rules.md)), `409 slug_taken`,
`403 taken_down`, `403 publishing_suspended`. Full shapes: `subrosa-cloud/openapi.json`.

| Route | Contract |
| --- | --- |
| `GET /api/v1/publications` | Session. `{ publication_url, profile, pages, sites, assistants }` for this account, taken-down items included and flagged. |
| `PUT /api/v1/publications/pages/{id}` | Session, CSRF for cookies. `{ slug, title, kind: note\|canvas, source_id, markdown }`. The service renders and keeps the sanitized HTML and `source_digest` = hex SHA-256 of `title`, a zero byte, `markdown`. One page per `source_id` per account. |
| `DELETE /api/v1/publications/pages/{id}` | Session. Deletes the page and its text at once. |
| `PUT` / `DELETE /api/v1/publications/sites/{id}` | Session. `{ title, home_page_id?, page_ids }`: the owner's live pages, once each, in navigation order. Deleting a site keeps its pages. |
| `PUT` / `DELETE /api/v1/publications/profile` | Session. `{ handle, display_name, bio }`. Opt-in; deleting removes the page. |
| `PUT` / `DELETE /api/v1/publications/profile/avatar` | Session. `application/octet-stream`, PNG, JPEG or WebP by its bytes, 256 KiB at most. |
| `PUT` / `DELETE /api/v1/publications/assistants/{id}` | Session. `{ source_id, name, description, category, instructions, starter, permissions, references }`. Permissions are tool keys, `notes` and `memory`; references are `{ name, text }` the publisher ticked. |
| `GET /api/v1/catalog/assistants` | **No session.** `?q=&category=&page=`, 24 summaries a page, most imported first. |
| `GET /api/v1/catalog/assistants/{id}` | **No session.** One live listing in full (`source_id` empty). |
| `POST /api/v1/catalog/assistants/{id}/import` | **No session.** The same, counted as one import. At most 10 a minute per address (`429 slow_down`), on top of the service-wide budget, so a script cannot inflate the public count. |
| `POST /api/v1/reports` | **No session.** `{ target_kind: page\|profile\|assistant, target \| target_id, reason, detail }`. One per address and target. |

On the publication origin only (the `Host` must be `[publication] url`, which
outside development is another host than `public_url`): `GET /p/{slug}`,
`GET /u/{handle}`, `GET /u/{handle}/avatar`, `GET /_pub/style.css` and the
report form `POST /_pub/report` (form-encoded). HTML pages carry
`Content-Security-Policy: default-src 'none'; style-src 'self'; img-src 'self'; form-action 'self'; base-uri 'none'; frame-ancestors 'none'`.

## Shared projects (8 October 2026)

End-to-end encrypted projects and group chats between accounts, a preview
until an independent review ([ADR-0098](adr/0098-a-shared-project-is-a-space-whose-key-changes-with-its-members.md)).
The protocol (identities, epochs, heads, HPKE wraps, objects, invitations,
safety numbers) is [security/spaces-protocol.md](security/spaces-protocol.md);
this section is the wire. Every route takes the ordinary session (cookie with
CSRF and origin, or a bearer) and the `x-subrosa-account-id` assertion. A
space answers `404` to anyone who is not a member.

| Method and route | Contract |
| --- | --- |
| `GET /api/v1/identity` | `{ version, public, sealed_private }` or `404`. `public` is the self-signed bundle `{ v, account_id, x25519, ed25519, created_at, signature }`; `sealed_private` an envelope under the vault key with context `subrosa:identity:v1:{account_uuid}`. |
| `PUT /api/v1/identity` | `{ expected_version, public, sealed_private }`, compare-and-swap like the vault. The bundle must name the session's account. `409` while the account belongs to any space. |
| `GET /api/v1/spaces` | The spaces this account is in: `{ id, owner_account_id, role, current_epoch, latest_sequence, member_count, pending_departures, created_at }`. At most 100 per account. |
| `POST /api/v1/spaces` | `{ head, wrapped_key }`: the epoch 1 head (owner alone, author = owner = caller, keys equal to the published ones) and the key sealed to the owner. |
| `GET /api/v1/spaces/{id}` | `{ id, owner_account_id, current_epoch, latest_sequence, members: [{ account_id, role, joined_epoch, identity }], heads: [{ epoch, head }], keys: [{ account_id, epoch, sealed }] (the caller's only), invitations (owner only: open or claimed, not admitted), departures: [{ account_id, epoch, statement }] }`. |
| `DELETE /api/v1/spaces/{id}` | Owner only. Deletes the space and everything in it. |
| `POST /api/v1/spaces/{id}/epochs` | `{ head, wrapped_keys: [{ account_id, epoch, sealed }], admit: [invitation_id] }`. The epoch must be `current + 1` (`409` otherwise); the author is the caller; the head's members, roles and keys become the service's rows; one key per member for the new epoch, earlier epochs only for newcomers; every newcomer through a claimed invitation in `admit`, admitted once. The owner may change anything but the owner; another member only removes the members with a pending departure (`403` otherwise). |
| `POST /api/v1/spaces/{id}/invitations` | Owner only. `{ id, token_hash, payload, expires_at }`: base64url SHA-256 of the token the link derives, the payload sealed under a key the link derives, one minute to seven days. At most 20 open. |
| `DELETE /api/v1/spaces/{id}/invitations/{invitation}` | Owner only. Withdraws an invitation not yet admitted. |
| `POST /api/v1/space-invitations/{id}/open` | `{ token_hash }`. `{ space_id, payload, expires_at }` for an open, unclaimed invitation; `404` for anything else. |
| `POST /api/v1/space-invitations/{id}/accept` | `{ token_hash, acceptance: { member, proof } }`. Claims once: the bundle must be the caller's published one; a second claim is `409`. The service cannot check `proof`; the owner's device does. |
| `POST /api/v1/spaces/{id}/leave` | A member other than the owner: `{ epoch, statement }` signed for the current epoch (`409` otherwise). Removes the membership and its keys at once and records the departure. |
| `GET /api/v1/spaces/{id}/objects?after=&limit=` | Members. `{ objects: [{ sequence, object_id, revision, parent_revision, kind, epoch, author_account_id, ciphertext, signature, deleted, created_at }], cursor, has_more }`, limit 1 to 500, pages under eight MiB. |
| `POST /api/v1/spaces/{id}/objects` | Members. `{ objects: [{ object_id, revision, parent_revision, kind, epoch, ciphertext, signature, deleted }] }`, 1 to 100, four MiB, one MiB each, kinds `project`, `note`, `file`, `conversation`, `message`, `profile`. Only under the current epoch (`409`), in the caller's name. A revision retried with the same bytes answers its first `{ revision, sequence }`; other bytes are `409`. At most 256 MiB per space. |

Associated data added to the table of section "Vault and cryptographic
envelope v1":

| Context | Associated data |
| --- | --- |
| Identity private keys, under the vault key | `subrosa:identity:v1:{account_uuid}` |
| Space object, under the epoch key | `subrosa:space-object:v1:{space_uuid}:{epoch}:{kind}:{object_uuid}:{revision_uuid}:{author_uuid}` |
| Invitation payload, under a key the link derives | `subrosa:invite:v1:{invitation_uuid}` |

## Carpe Diem device keys (30 September 2026)

The service can vouch to Carpe Diem for a device so that the device obtains its own `cdm_` key, and it asks Carpe Diem to revoke that key when the device goes. It never sees the key. The full wire contract, shared with Carpe Diem, is [`carpe-diem-partner-contract.md`](carpe-diem-partner-contract.md); the decision and its bound are [ADR-0069](adr/0069-the-account-gives-birth-to-a-carpe-diem-device-key.md).

| Method and route | Contract |
| --- | --- |
| `POST /api/v1/carpe-diem/assertion` | `404 not_found` when the deployment has no Carpe Diem partner, before any session is read. Otherwise a native bearer session on a live device, authenticated within five minutes (`403 recent_auth_required`), or a browser session with a `subrosa-device-proof` from a live browser device bound to the request body (`ath`), which need not be recent; a browser session without one answers `403 device_required`. 5 per minute per account. A browser device's assertion carries `kind: "browser"` and `bound` (partner contract section 7). Body `{ jkt }`, the 43-character RFC 7638 thumbprint of the app's ephemeral P-256 key. Returns `{ assertion, expires_at }`: an ES256 JWS, `typ` `partner-assertion+jwt`, valid 120 seconds, which the app carries to Carpe Diem with a proof from the same key. |

Revocations are durable rows (`partner_revocations`) written in the transaction of a device revocation (`device_revoked`), a native sign-out through `/api/v1/session/renounce` (`signed_out`) or an account deletion (`account_deleted`, every device, and Carpe Diem forgets the link). The maintenance loop delivers them in order until Carpe Diem answers `2xx`, backing off from one minute to six hours. Sanitising a restored database enqueues one `device_revoked` row per device that was live before it, and an explicit device revocation always enqueues, even for a device already marked revoked, so no key outlives a restore unrevocable. This is the service's only outbound call besides OIDC and object storage.

## Errors, operational boundaries and verification

| Status | Code | Meaning |
| --- | --- | --- |
| 400 | `invalid_request` | Malformed/unsupported request or cursor. |
| 401 | `unauthorized` | Missing, expired, revoked or replayed authorization. |
| 403 | `forbidden` | Origin/CSRF/authorization check failed. |
| 403 | `recent_auth_required` | Sign in again before a sensitive action. |
| 404 | `not_found` | Missing or invisible item. |
| 409 | `account_mismatch` | The session account changed relative to the client vault context; lock and refresh explicitly. |
| 409 | `conflict` | Version, idempotency, immutable-ID or pairing approval conflict. |
| 413 | `quota_exceeded` | Storage or body-size bound exceeded. |
| 413 | `storage_files_full` | A blob would take the room kept for the journal (ADR-0110). |
| 428 | `authorization_pending` | Browser device approval still required. |
| 429 | `slow_down` | Throttle; honor `Retry-After: 5`. |
| 503 | `unavailable` | Infrastructure failure, with no sensitive provider detail. |

Independent signed erasure records are persisted in a separate production bucket and replayed before serving traffic. `restore-sanitize` invalidates restored sessions/refresh families and replays that ledger while the identity provider may be offline. Bucket retention/Object Lock, signing-key backup separation and the production restore rehearsal remain operator responsibilities. Details and threat boundaries are in the cloud README.

Local verification includes real PostgreSQL, signed OIDC/JWKS fixtures, negative nonce/audience/signature/browser-binding cases, CSRF, PKCE, refresh replay including concurrent rotation, tenant isolation, CAS, retained siblings and explicit resolution, bounded filtered pagination, immutable blobs, quota, pairing across token rotation, restored-session invalidation and authenticated deletion replay after a simulated database restore. These tests do not claim a production passkey tenant, live S3 conditional-write/retention validation, independent security audit, load test, notarized app release or public deployment.

## Browser device proof (8 October 2026)

A browser device ([ADR-0096](adr/0096-a-browser-is-a-device.md)) holds no bearer session and no device secret. Each call that acts as the device carries `subrosa-device-proof`, a compact ES256 JWS signed with the browser's non-extractable P-256 key:

- header `{ "alg": "ES256", "typ": "subrosa-device+jwt", "kid": "<device uuid>" }`, or, for the admission only, `"jwk": { "kty": "EC", "crv": "P-256", "x", "y" }` instead of `kid` (never both, never a private member);
- claims `{ "htm": "POST", "htu": "<public_url><path>", "iat", "jti", "ath" }`: `htu` compared exactly, `iat` within 60 seconds, `jti` 16 to 128 characters and single use (kept two minutes), `ath` = base64url(SHA-256(the exact request body bytes)) on every route, so a proof lifted from one request cannot carry another admission, name or thumbprint. The client builds the body string once, hashes it and sends that same string; the service hashes the raw bytes before parsing them. Since 10 October 2026: before, only the assertion route carried `ath`, over the `jkt` value alone;
- signature raw `r||s`. The key must be a live `browser` device of the session's account. Any failure is `401 device_proof_invalid`.

The browser seals the minted `cdm_` key with AES-GCM under a second non-extractable key, authenticated data `subrosa:browser-key:v1:{account_uuid}:{device_uuid}`, in IndexedDB; never in `localStorage`.

