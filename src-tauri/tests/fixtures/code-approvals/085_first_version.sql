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
    public_key TEXT NOT NULL,
    algorithm TEXT NOT NULL,
    protection TEXT NOT NULL,
    created_at TEXT NOT NULL,
    revoked_at TEXT
);
