-- An approval a supervised code run waits on, answered from the phone (lot
-- C6.2, ADR-0130 addendum). Comments here carry no semicolon, the runner
-- splits on them.
--
-- code_approvals is the desktop's own record of what the runtime waits on,
-- and it never travels. It is what a decision from the phone is checked
-- against: the run, the call, the hash of the call's full arguments as this
-- device judged them, the nonce it drew, the expiry by its own clock. status
-- is open, claimed (a phone decision passed every check and is being handed
-- to the runtime) or closed. answered_by says who closed it (desk, phone,
-- expiry, gone). Every transition is a conditional update, so the first valid
-- answer wins and a second one finds nothing open.
CREATE TABLE IF NOT EXISTS code_approvals (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    session_id TEXT NOT NULL,
    call_id TEXT NOT NULL,
    tool TEXT NOT NULL,
    rule_key TEXT NOT NULL,
    args_sha256 TEXT NOT NULL,
    nonce TEXT NOT NULL UNIQUE,
    opened_at TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    status TEXT NOT NULL,
    outcome TEXT,
    answered_by TEXT,
    decision_id TEXT,
    closed_at TEXT
);

CREATE INDEX IF NOT EXISTS code_approvals_open ON code_approvals(status, run_id, call_id);

-- What the phone sees of an open approval, written by the device that runs
-- the run and synchronised sealed under the vault key, routing class
-- artifact. summary is the command as the card shows it, secret-shaped words
-- masked. status is open, answered, expired or gone. It never authorises
-- anything where it lands.
CREATE TABLE IF NOT EXISTS code_approval_requests (
    id TEXT PRIMARY KEY,
    run_id TEXT NOT NULL,
    device_id TEXT,
    call_id TEXT NOT NULL,
    tool TEXT NOT NULL,
    summary TEXT NOT NULL DEFAULT '',
    rule TEXT NOT NULL DEFAULT '',
    args_sha256 TEXT NOT NULL,
    nonce TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    status TEXT NOT NULL,
    outcome TEXT,
    created_at TEXT NOT NULL,
    updated_at TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS code_approval_requests_updated ON code_approval_requests(updated_at);

-- A decision written on the phone, signed by its approval key, synchronised
-- sealed. The desktop applies it only when every field matches its own
-- record of the approval and the signature verifies with a key it holds.
CREATE TABLE IF NOT EXISTS code_approval_decisions (
    id TEXT PRIMARY KEY,
    request_id TEXT NOT NULL,
    run_id TEXT NOT NULL,
    call_id TEXT NOT NULL,
    args_sha256 TEXT NOT NULL,
    nonce TEXT NOT NULL,
    expires_at TEXT NOT NULL,
    choice TEXT NOT NULL,
    device_id TEXT NOT NULL,
    key_id TEXT NOT NULL,
    signed_at TEXT NOT NULL,
    signature TEXT NOT NULL
);

-- What the desktop made of each decision it received, once: accepted or
-- refused, and why. A decision already judged is never judged again, and a
-- nonce that served once never serves again.
CREATE TABLE IF NOT EXISTS code_approval_verdicts (
    decision_id TEXT PRIMARY KEY,
    request_id TEXT NOT NULL,
    verdict TEXT NOT NULL,
    reason TEXT NOT NULL,
    at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS code_approval_nonces (
    nonce TEXT PRIMARY KEY,
    used_at TEXT NOT NULL
);

-- An approval key: the public half of a P-256 key a phone made in its Secure
-- Enclave (or its keychain, on a simulator) behind Face ID, synchronised
-- sealed, so only a device admitted to the vault can enroll one. revoked_at
-- set means the key signs nothing any more.
CREATE TABLE IF NOT EXISTS code_approval_keys (
    id TEXT PRIMARY KEY,
    device_id TEXT NOT NULL,
    device_name TEXT NOT NULL DEFAULT '',
    public_key TEXT NOT NULL,
    algorithm TEXT NOT NULL,
    protection TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);

-- A library that ran the first version of this file (before pass 2 of C6.2,
-- never in a published build) has the key table without the device name.
-- The column is added here, and the runner takes a column already there as
-- this file's own effect.
ALTER TABLE code_approval_keys ADD COLUMN device_name TEXT NOT NULL DEFAULT '';

-- What this device itself trusts of an approval key, and never sends (pass 2
-- of C6.2). A key signs nothing here until the person accepted it ON THIS
-- DEVICE, comparing its fingerprint with the phone's: accepted_at, with the
-- public key and the device pinned as they were shown. A key ever seen
-- revoked, here or in a received row, keeps revoked_at for good. A received
-- row is a transport, never an acceptance.
CREATE TABLE IF NOT EXISTS code_approval_key_trust (
    key_id TEXT PRIMARY KEY,
    device_id TEXT,
    public_key TEXT,
    fingerprint TEXT,
    accepted_at TEXT,
    revoked_at TEXT
);

-- A revocation is monotone: a key row once revoked is never written back
-- without its revocation, nor with another public key or device (a received
-- row that tries is refused and set aside, ADR-0109 addendum).
CREATE TRIGGER IF NOT EXISTS code_approval_keys_stay_revoked BEFORE UPDATE ON code_approval_keys
WHEN (OLD.revoked_at IS NOT NULL AND NEW.revoked_at IS NULL) OR NEW.public_key IS NOT OLD.public_key OR NEW.device_id IS NOT OLD.device_id
BEGIN
    SELECT RAISE(ABORT, 'an approval key stays as it was enrolled, and revoked once revoked');
END;

-- Every revocation this device sees is kept in its own trust, for good.
CREATE TRIGGER IF NOT EXISTS code_approval_keys_revocation_kept_insert AFTER INSERT ON code_approval_keys
WHEN NEW.revoked_at IS NOT NULL
BEGIN
    INSERT INTO code_approval_key_trust(key_id, revoked_at) VALUES (NEW.id, NEW.revoked_at)
    ON CONFLICT(key_id) DO UPDATE SET revoked_at = COALESCE(code_approval_key_trust.revoked_at, excluded.revoked_at);
END;

CREATE TRIGGER IF NOT EXISTS code_approval_keys_revocation_kept_update AFTER UPDATE ON code_approval_keys
WHEN NEW.revoked_at IS NOT NULL
BEGIN
    INSERT INTO code_approval_key_trust(key_id, revoked_at) VALUES (NEW.id, NEW.revoked_at)
    ON CONFLICT(key_id) DO UPDATE SET revoked_at = COALESCE(code_approval_key_trust.revoked_at, excluded.revoked_at);
END;

-- A key row deleted (by its device, or by a peer) is a revocation here.
CREATE TRIGGER IF NOT EXISTS code_approval_keys_revocation_kept_delete AFTER DELETE ON code_approval_keys
BEGIN
    INSERT INTO code_approval_key_trust(key_id, revoked_at) VALUES (OLD.id, strftime('%Y-%m-%dT%H:%M:%SZ','now'))
    ON CONFLICT(key_id) DO UPDATE SET revoked_at = COALESCE(code_approval_key_trust.revoked_at, excluded.revoked_at);
END;
