use sqlx::query::query;
use sqlx::row::Row as _;
use sqlx_sqlite::SqlitePool;

/// Every migration file this build knows, and whether the database has
/// already taken it. A file is replayed once per checksum: the runner used
/// to replay all of them at every launch (each is idempotent), which cost a
/// few hundred statements of `IF NOT EXISTS` before the first window. The
/// `ensure_column` calls between the files stay: they are cheap and they are
/// what makes a database from before any given file catch up.
const SCHEMA_LEDGER: &str = "CREATE TABLE IF NOT EXISTS schema_migrations (
        name TEXT PRIMARY KEY,
        checksum TEXT NOT NULL,
        applied_at TEXT NOT NULL
    )";

fn checksum(sql: &str) -> String {
    use sha2::Digest as _;
    let digest = sha2::Sha256::digest(sql.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

async fn already_applied(
    pool: &SqlitePool,
    name: &str,
    sum: &str,
) -> Result<bool, sqlx::error::Error> {
    let row = query("SELECT checksum FROM schema_migrations WHERE name = ?1")
        .bind(name)
        .fetch_optional(pool)
        .await?;
    Ok(row.is_some_and(|row| row.get::<String, _>("checksum") == sum))
}

async fn record_applied(
    pool: &SqlitePool,
    name: &str,
    sum: &str,
) -> Result<(), sqlx::error::Error> {
    query(
        "INSERT INTO schema_migrations (name, checksum, applied_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(name) DO UPDATE SET checksum = excluded.checksum,
                                        applied_at = excluded.applied_at",
    )
    .bind(name)
    .bind(sum)
    .bind(chrono::Utc::now().to_rfc3339())
    .execute(pool)
    .await?;
    Ok(())
}

/// Replay one `;`-separated migration file unless this exact file has run.
async fn replay(pool: &SqlitePool, name: &str, sql: &str) -> Result<(), sqlx::error::Error> {
    let statements = sql
        .split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .map(str::to_string)
        .collect();
    replay_statements(pool, name, sql, statements).await
}

/// Replay already-split statements unless this exact file has run.
async fn replay_statements(
    pool: &SqlitePool,
    name: &str,
    sql: &str,
    statements: Vec<String>,
) -> Result<(), sqlx::error::Error> {
    let sum = checksum(sql);
    if already_applied(pool, name, &sum).await? {
        return Ok(());
    }
    for statement in statements {
        match query(sqlx::sql_str::AssertSqlSafe(statement.as_str()))
            .execute(pool)
            .await
        {
            Ok(_) => {}
            // Two runners can both find a file not yet applied (the app and a
            // helper opening the same database at launch). The loser of an
            // `ADD COLUMN` then finds the column already there: that is the
            // file's effect, not a failure, exactly as `ensure_column` treats it.
            Err(error)
                if added_column(&statement)
                    .is_some_and(|column| is_duplicate_column_error(&error, column)) => {}
            Err(error) => return Err(error),
        }
    }
    record_applied(pool, name, &sum).await
}

/// The column an `ALTER TABLE <table> ADD [COLUMN] <name> …` statement adds.
/// The first statement of a file carries the file's header comment, so the
/// `--` lines before it are skipped: otherwise the tolerance of a column
/// already there never applies to a file that opens with its `ALTER`.
fn added_column(statement: &str) -> Option<&str> {
    let mut code = statement.trim_start();
    while code.starts_with("--") {
        code = code
            .split_once('\n')
            .map_or("", |(_, rest)| rest)
            .trim_start();
    }
    let mut words = code.split_whitespace();
    let is =
        |word: Option<&str>, expected: &str| word.is_some_and(|w| w.eq_ignore_ascii_case(expected));
    if !is(words.next(), "ALTER") || !is(words.next(), "TABLE") {
        return None;
    }
    words.next()?;
    if !is(words.next(), "ADD") {
        return None;
    }
    let next = words.next()?;
    let column = if next.eq_ignore_ascii_case("COLUMN") {
        words.next()?
    } else {
        next
    };
    Some(column.trim_matches(|c| c == '"' || c == '`' || c == '[' || c == ']'))
}

/// The files the runner knows, for the ledger test and the diagnostics.
pub async fn applied_migrations(
    pool: &SqlitePool,
) -> Result<Vec<(String, String)>, sqlx::error::Error> {
    let rows = query("SELECT name, applied_at FROM schema_migrations ORDER BY name")
        .fetch_all(pool)
        .await?;
    Ok(rows
        .into_iter()
        .map(|row| (row.get("name"), row.get("applied_at")))
        .collect())
}

/// Migrations run one at a time per process. Two pools opening the same file
/// at once (a resume sweep and the first command, or the test that starts
/// eight) used to race on `CREATE VIRTUAL TABLE notes_fts`, and the loser
/// failed with SQLITE_SCHEMA ("vtable constructor failed"). Every statement
/// is idempotent, so the second runner finds the work done.
static MIGRATION_LOCK: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

pub async fn run_migrations(_pool: &SqlitePool) -> Result<(), sqlx::error::Error> {
    let _serialised = MIGRATION_LOCK.lock().await;
    crate::diagnostics::mark("database open");
    query(SCHEMA_LEDGER).execute(_pool).await?;
    replay(
        _pool,
        "001_init.sql",
        include_str!("../../migrations/001_init.sql"),
    )
    .await?;
    ensure_column(
        _pool,
        "recording_sessions",
        "source_mode",
        "TEXT NOT NULL DEFAULT 'microphone_only'",
    )
    .await?;
    ensure_column(_pool, "recording_sessions", "permission_summary", "TEXT").await?;
    ensure_column(
        _pool,
        "audio_artifacts",
        "source",
        "TEXT NOT NULL DEFAULT 'microphone'",
    )
    .await?;
    ensure_column(_pool, "audio_artifacts", "partial_path", "TEXT").await?;
    ensure_column(
        _pool,
        "audio_artifacts",
        "status",
        "TEXT NOT NULL DEFAULT 'valid'",
    )
    .await?;
    ensure_column(
        _pool,
        "audio_artifacts",
        "expected_duration_ms",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    ensure_column(_pool, "audio_artifacts", "validation_summary", "TEXT").await?;
    ensure_column(_pool, "audio_artifacts", "last_error", "TEXT").await?;
    ensure_column(_pool, "transcripts", "recording_session_id", "TEXT").await?;
    ensure_column(_pool, "transcripts", "source_artifact_id", "TEXT").await?;
    ensure_column(_pool, "transcripts", "source", "TEXT").await?;
    ensure_column(_pool, "transcripts", "start_ms", "INTEGER").await?;
    ensure_column(_pool, "transcripts", "end_ms", "INTEGER").await?;
    ensure_column(_pool, "transcripts", "turn_index", "INTEGER").await?;
    ensure_column(
        _pool,
        "transcripts",
        "source_mode",
        "TEXT NOT NULL DEFAULT 'microphone_only'",
    )
    .await?;
    ensure_column(_pool, "recording_checkpoints", "source", "TEXT").await?;
    ensure_column(_pool, "recording_checkpoints", "source_artifact_id", "TEXT").await?;
    ensure_column(_pool, "folders", "description", "TEXT").await?;
    // Folder names don't need to be unique — each folder has a stable
    // UUID, and the user may legitimately want two "Inbox"es etc.
    drop_index_if_exists(_pool, "idx_folders_active_name").await?;
    replay(
        _pool,
        "002_source_modes.sql",
        include_str!("../../migrations/002_source_modes.sql"),
    )
    .await?;
    replay(
        _pool,
        "003_generation_blocks.sql",
        include_str!("../../migrations/003_generation_blocks.sql"),
    )
    .await?;
    replay(
        _pool,
        "004_dictionary.sql",
        include_str!("../../migrations/004_dictionary.sql"),
    )
    .await?;
    replay(
        _pool,
        "005_dictation_history.sql",
        include_str!("../../migrations/005_dictation_history.sql"),
    )
    .await?;
    // The dedupe DELETE in this migration scans `transcripts`, so only run it
    // until the unique index exists. Once present, there is nothing left to
    // dedupe and re-running on every startup would be wasted work.
    if !index_exists(_pool, "idx_transcripts_session_source_turn").await? {
        replay(
            _pool,
            "006_transcript_turn_uniqueness.sql",
            include_str!("../../migrations/006_transcript_turn_uniqueness.sql"),
        )
        .await?;
    }
    replay(
        _pool,
        "007_agent.sql",
        include_str!("../../migrations/007_agent.sql"),
    )
    .await?;
    ensure_column(_pool, "agent_tasks", "hermes_session_id", "TEXT").await?;
    // `model` records the chat model this session last ran with, so reopening a
    // mobile (agent-lite) chat restores its model in the picker and a
    // mid-conversation switch is remembered. NULL means "use the app default".
    ensure_column(_pool, "agent_tasks", "model", "TEXT").await?;
    // `external_id` records the Hermes-side identity of hydrated agent
    // messages so concurrent hydrations cannot double-insert the same
    // message. The dedupe DELETE in this migration scans `agent_messages`,
    // so only run it until the unique index exists (matching the pattern
    // used for migration 006 above).
    ensure_column(_pool, "agent_messages", "external_id", "TEXT").await?;
    if !index_exists(_pool, "idx_agent_messages_task_external_id").await? {
        replay(
            _pool,
            "008_agent_message_identity.sql",
            include_str!("../../migrations/008_agent_message_identity.sql"),
        )
        .await?;
    }
    replay(
        _pool,
        "009_session_folders.sql",
        include_str!("../../migrations/009_session_folders.sql"),
    )
    .await?;
    replay(
        _pool,
        "010_memory.sql",
        include_str!("../../migrations/010_memory.sql"),
    )
    .await?;
    replay(
        _pool,
        "011_background_jobs.sql",
        include_str!("../../migrations/011_background_jobs.sql"),
    )
    .await?;
    // Shot continuity: a generation can continue an earlier clip, starting from
    // a frame taken near its end. The link belongs on the durable row, not in
    // the webview - the render outlives the session that queued it, so a chain
    // held only in React state loses its parent when the app is closed
    // mid-render (ADR-0018). `parent_handoff_seconds` is where in the parent
    // the frame was taken, so assembly can trim its tail exactly at the seam.
    ensure_column(_pool, "media_jobs", "parent_artifact_id", "TEXT").await?;
    ensure_column(_pool, "media_jobs", "parent_handoff_seconds", "REAL").await?;
    // What the render was quoted at, so a chain can total what it cost without
    // the frontend having to remember prices across restarts.
    ensure_column(_pool, "media_jobs", "cost_credits", "REAL").await?;
    // The HTTP status that killed the job, next to the message. Backends answer
    // several distinct failures with near-identical prose - a job the operator
    // dropped (404) reads much like one whose provider key was revoked (410) -
    // and without the code a failed row cannot be told apart after the fact,
    // which is exactly the hole a real incident fell into.
    ensure_column(_pool, "media_jobs", "error_status", "INTEGER").await?;
    // Who queued the job. NULL or "studio" is a hand-run generation; a
    // workflow run's renders say "workflow" so the Studio surfaces do not
    // file and dismiss a row the run is still waiting on (ADR-0021).
    ensure_column(_pool, "media_jobs", "source", "TEXT").await?;
    // What the queuing surface needs back with the result, opaque here: a
    // retouch keeps its version lineage on the row so a version that lands
    // while the app is closed still joins its session (ADR-0070). `composite`
    // is the zone to merge the result back into, consumed at delivery and
    // never sent to the webview.
    ensure_column(_pool, "media_jobs", "client_context", "TEXT").await?;
    ensure_column(_pool, "media_jobs", "composite", "TEXT").await?;
    // Calendar context lands ON the note, as columns — deliberately not a
    // `meetings` table. The product specs forbid a meeting object and a
    // calendar surface; a table would be exactly that second noun. These
    // three say what a note is called, when it was scheduled, and who was
    // invited. All NULL for every note that has no event, which is what "the
    // app behaves as it always has" means.
    ensure_column(_pool, "notes", "calendar_event_id", "TEXT").await?;
    ensure_column(_pool, "notes", "scheduled_start", "TEXT").await?;
    ensure_column(_pool, "notes", "attendees_json", "TEXT").await?;
    replay(
        _pool,
        "019_council.sql",
        include_str!("../../migrations/019_council.sql"),
    )
    .await?;
    replay(
        _pool,
        "018_shot_lists.sql",
        include_str!("../../migrations/018_shot_lists.sql"),
    )
    .await?;
    replay(
        _pool,
        "017_bible.sql",
        include_str!("../../migrations/017_bible.sql"),
    )
    .await?;
    replay(
        _pool,
        "016_ingests.sql",
        include_str!("../../migrations/016_ingests.sql"),
    )
    .await?;
    replay(
        _pool,
        "015_note_summaries.sql",
        include_str!("../../migrations/015_note_summaries.sql"),
    )
    .await?;
    replay(
        _pool,
        "014_agent_actions.sql",
        include_str!("../../migrations/014_agent_actions.sql"),
    )
    .await?;
    replay(
        _pool,
        "013_briefs.sql",
        include_str!("../../migrations/013_briefs.sql"),
    )
    .await?;
    replay(
        _pool,
        "012_workflow_runs.sql",
        include_str!("../../migrations/012_workflow_runs.sql"),
    )
    .await?;
    // What a verdict reads when the work left no trace on disk. Not every
    // mandate produces files: ask for an analysis or a rewrite and the
    // deliverable is what the agent said. The transcript lives in the runtime,
    // so the shell hands the reply in and it is stored here for the reason
    // every long job stores its inputs (ADR-0018) -- a verdict re-driven after
    // a relaunch must still hold the thing it was judging.
    ensure_column(_pool, "council_verdicts", "reply", "TEXT").await?;

    // Settings › Storage can delete the audio of a transcribed note; the row
    // stays (transcripts reference it) and records when its file went.
    ensure_column(_pool, "audio_artifacts", "purged_at", "TEXT").await?;

    // What left the machine: one row per outbound request (shapes, never
    // contents), read by Settings > Privacy.
    replay(
        _pool,
        "021_egress_ledger.sql",
        include_str!("../../migrations/021_egress_ledger.sql"),
    )
    .await?;

    // Full-text search over notes, transcripts, memories and conversations.
    // The file defines triggers, whose bodies carry semicolons, so it goes
    // through the statement-aware splitter rather than `split(';')`.
    replay_statements(
        _pool,
        "020_search.sql",
        include_str!("../../migrations/020_search.sql"),
        split_sql_statements(include_str!("../../migrations/020_search.sql")),
    )
    .await?;
    replay(
        _pool,
        "022_note_passages.sql",
        include_str!("../../migrations/022_note_passages.sql"),
    )
    .await?;
    replay(
        _pool,
        "023_accounts_sync.sql",
        include_str!("../../migrations/023_accounts_sync.sql"),
    )
    .await?;
    replay(
        _pool,
        "024_shares.sql",
        include_str!("../../migrations/024_shares.sql"),
    )
    .await?;
    replay(
        _pool,
        "025_errands.sql",
        include_str!("../../migrations/025_errands.sql"),
    )
    .await?;
    for table in [
        "account_sync_outbox",
        "account_sync_inbox",
        "account_sync_conflicts",
    ] {
        ensure_column(
            _pool,
            table,
            "resolved_revisions",
            "TEXT NOT NULL DEFAULT '[]'",
        )
        .await?;
    }
    ensure_column(
        _pool,
        "account_file_manifests",
        "source_kind",
        "TEXT NOT NULL DEFAULT 'audio'",
    )
    .await?;
    ensure_column(
        _pool,
        "account_file_uploads",
        "source_kind",
        "TEXT NOT NULL DEFAULT 'audio'",
    )
    .await?;
    ensure_column(_pool, "account_file_uploads", "source_path", "TEXT").await?;
    ensure_column(_pool, "account_file_uploads", "source_format", "TEXT").await?;
    ensure_column(_pool, "account_sync_control", "last_sync_error", "TEXT").await?;
    // 026_account_device_renewal.sql shipped without being wired in here, so
    // no database ever took it and every device renewal failed on the missing
    // column. It is folded into an idempotent `ensure_column` rather than
    // replayed: the file is a bare ALTER, which a hand-patched database would
    // refuse.
    ensure_column(_pool, "account_sync_control", "renew_attempted_at", "TEXT").await?;
    replay(
        _pool,
        "027_assistants.sql",
        include_str!("../../migrations/027_assistants.sql"),
    )
    .await?;
    replay(
        _pool,
        "028_assistant_conversations.sql",
        include_str!("../../migrations/028_assistant_conversations.sql"),
    )
    .await?;
    replay(
        _pool,
        "029_assistant_media.sql",
        include_str!("../../migrations/029_assistant_media.sql"),
    )
    .await?;
    replay(
        _pool,
        "030_assistant_reference_progress.sql",
        include_str!("../../migrations/030_assistant_reference_progress.sql"),
    )
    .await?;
    replay(
        _pool,
        "031_agent_task_titles.sql",
        include_str!("../../migrations/031_agent_task_titles.sql"),
    )
    .await?;
    replay(
        _pool,
        "032_studio_projects.sql",
        include_str!("../../migrations/032_studio_projects.sql"),
    )
    .await?;
    replay(
        _pool,
        "033_shot_list_retries.sql",
        include_str!("../../migrations/033_shot_list_retries.sql"),
    )
    .await?;
    replay(
        _pool,
        "034_account_sync_issues.sql",
        include_str!("../../migrations/034_account_sync_issues.sql"),
    )
    .await?;
    replay(
        _pool,
        "035_autonomous_changes.sql",
        include_str!("../../migrations/035_autonomous_changes.sql"),
    )
    .await?;
    replay(
        _pool,
        "036_outbox_compaction.sql",
        include_str!("../../migrations/036_outbox_compaction.sql"),
    )
    .await?;
    replay(
        _pool,
        "037_transcription_chunks.sql",
        include_str!("../../migrations/037_transcription_chunks.sql"),
    )
    .await?;
    replay(
        _pool,
        "038_sync_removed_files.sql",
        include_str!("../../migrations/038_sync_removed_files.sql"),
    )
    .await?;
    replay(
        _pool,
        "039_studio_library.sql",
        include_str!("../../migrations/039_studio_library.sql"),
    )
    .await?;
    replay(
        _pool,
        "040_studio_workflows.sql",
        include_str!("../../migrations/040_studio_workflows.sql"),
    )
    .await?;
    replay(
        _pool,
        "041_cloned_voices.sql",
        include_str!("../../migrations/041_cloned_voices.sql"),
    )
    .await?;
    replay(
        _pool,
        "043_session_folder_sync.sql",
        include_str!("../../migrations/043_session_folder_sync.sql"),
    )
    .await?;
    replay(
        _pool,
        "044_memory_sources.sql",
        include_str!("../../migrations/044_memory_sources.sql"),
    )
    .await?;
    replay(
        _pool,
        "045_reply_ratings.sql",
        include_str!("../../migrations/045_reply_ratings.sql"),
    )
    .await?;
    replay_statements(
        _pool,
        "046_temporary_chats.sql",
        include_str!("../../migrations/046_temporary_chats.sql"),
        split_sql_statements(include_str!("../../migrations/046_temporary_chats.sql")),
    )
    .await?;
    replay(
        _pool,
        "048_projects.sql",
        include_str!("../../migrations/048_projects.sql"),
    )
    .await?;
    replay_statements(
        _pool,
        "050_reply_ratings_follow_chats.sql",
        include_str!("../../migrations/050_reply_ratings_follow_chats.sql"),
        split_sql_statements(include_str!(
            "../../migrations/050_reply_ratings_follow_chats.sql"
        )),
    )
    .await?;
    replay(
        _pool,
        "054_saved_items.sql",
        include_str!("../../migrations/054_saved_items.sql"),
    )
    .await?;
    replay(
        _pool,
        "057_research.sql",
        include_str!("../../migrations/057_research.sql"),
    )
    .await?;
    replay(
        _pool,
        "058_study.sql",
        include_str!("../../migrations/058_study.sql"),
    )
    .await?;
    replay(
        _pool,
        "060_assignments.sql",
        include_str!("../../migrations/060_assignments.sql"),
    )
    .await?;
    replay(
        _pool,
        "063_connectors.sql",
        include_str!("../../migrations/063_connectors.sql"),
    )
    .await?;
    replay(
        _pool,
        "064_skill_packs.sql",
        include_str!("../../migrations/064_skill_packs.sql"),
    )
    .await?;
    replay(
        _pool,
        "068_health.sql",
        include_str!("../../migrations/068_health.sql"),
    )
    .await?;
    replay(
        _pool,
        "069_finance.sql",
        include_str!("../../migrations/069_finance.sql"),
    )
    .await?;
    replay(
        _pool,
        "071_spaces.sql",
        include_str!("../../migrations/071_spaces.sql"),
    )
    .await?;
    replay(
        _pool,
        "074_connector_relays.sql",
        include_str!("../../migrations/074_connector_relays.sql"),
    )
    .await?;
    replay(
        _pool,
        "075_connector_object_ids.sql",
        include_str!("../../migrations/075_connector_object_ids.sql"),
    )
    .await?;
    replay(
        _pool,
        "076_sync_last_received.sql",
        include_str!("../../migrations/076_sync_last_received.sql"),
    )
    .await?;
    // Triggers carry semicolons of their own, so this file is split on
    // statement boundaries rather than on every `;`.
    replay_statements(
        _pool,
        "077_account_storage.sql",
        include_str!("../../migrations/077_account_storage.sql"),
        split_sql_statements(include_str!("../../migrations/077_account_storage.sql")),
    )
    .await?;
    replay(
        _pool,
        "078_account_preferences.sql",
        include_str!("../../migrations/078_account_preferences.sql"),
    )
    .await?;
    replay(
        _pool,
        "079_workflow_node_cache.sql",
        include_str!("../../migrations/079_workflow_node_cache.sql"),
    )
    .await?;
    replay(
        _pool,
        "081_studio_workflow_versions.sql",
        include_str!("../../migrations/081_studio_workflow_versions.sql"),
    )
    .await?;
    replay(
        _pool,
        "082_code_runs.sql",
        include_str!("../../migrations/082_code_runs.sql"),
    )
    .await?;
    replay(
        _pool,
        "083_code_run_steps.sql",
        include_str!("../../migrations/083_code_run_steps.sql"),
    )
    .await?;
    replay_statements(
        _pool,
        "088_code_run_mirrors.sql",
        include_str!("../../migrations/088_code_run_mirrors.sql"),
        split_sql_statements(include_str!("../../migrations/088_code_run_mirrors.sql")),
    )
    .await?;
    replay_statements(
        _pool,
        "085_code_approvals.sql",
        include_str!("../../migrations/085_code_approvals.sql"),
        split_sql_statements(include_str!("../../migrations/085_code_approvals.sql")),
    )
    .await?;
    // A team's task cards and their append-only log, children of
    // council_mandates (lot C7.2): triggers, so the statement-aware splitter.
    replay_statements(
        _pool,
        "087_code_team_tasks.sql",
        include_str!("../../migrations/087_code_team_tasks.sql"),
        split_sql_statements(include_str!("../../migrations/087_code_team_tasks.sql")),
    )
    .await?;
    // The loop of a team: its seven phases as rows (lot C7.5).
    replay_statements(
        _pool,
        "095_code_team_loop.sql",
        include_str!("../../migrations/095_code_team_loop.sql"),
        split_sql_statements(include_str!("../../migrations/095_code_team_loop.sql")),
    )
    .await?;
    // Lot C7.6: the team's queue on a run mirror (migration 096).
    replay_statements(
        _pool,
        "096_code_run_mirror_team.sql",
        include_str!("../../migrations/096_code_run_mirror_team.sql"),
        split_sql_statements(include_str!(
            "../../migrations/096_code_run_mirror_team.sql"
        )),
    )
    .await?;
    // Lot C7.7: the trees of the team's parallel builders (migration 097).
    replay_statements(
        _pool,
        "097_code_team_parallel.sql",
        include_str!("../../migrations/097_code_team_parallel.sql"),
        split_sql_statements(include_str!("../../migrations/097_code_team_parallel.sql")),
    )
    .await?;
    // Lot C6.4: the sandbox of a code run, on its row and its mirror. The
    // number is the lot's provisional one (ADR-0130 addendum of 2026-11-18).
    replay_statements(
        _pool,
        "089_code_run_sandbox.sql",
        include_str!("../../migrations/089_code_run_sandbox.sql"),
        split_sql_statements(include_str!("../../migrations/089_code_run_sandbox.sql")),
    )
    .await?;
    // Lot C8.2: the provenance journal of a code run, appended to only and
    // chained by hash (ADR-0131). Its number was reserved by the Code plan,
    // so it is replayed after 089.
    replay_statements(
        _pool,
        "086_code_run_events.sql",
        include_str!("../../migrations/086_code_run_events.sql"),
        split_sql_statements(include_str!("../../migrations/086_code_run_events.sql")),
    )
    .await?;
    // Lot C8.4: a code task born of a meeting note (ADR-0146).
    replay_statements(
        _pool,
        "092_code_meeting_tasks.sql",
        include_str!("../../migrations/092_code_meeting_tasks.sql"),
        split_sql_statements(include_str!("../../migrations/092_code_meeting_tasks.sql")),
    )
    .await?;
    // Lot C8.6, second pass: the oracle's questions counted in the run's row.
    replay_statements(
        _pool,
        "094_code_oracle_questions.sql",
        include_str!("../../migrations/094_code_oracle_questions.sql"),
        split_sql_statements(include_str!(
            "../../migrations/094_code_oracle_questions.sql"
        )),
    )
    .await?;
    replay(
        _pool,
        "110_note_assets.sql",
        include_str!("../../migrations/110_note_assets.sql"),
    )
    .await?;
    replay(
        _pool,
        "111_media_job_project.sql",
        include_str!("../../migrations/111_media_job_project.sql"),
    )
    .await?;
    let named = crate::connectors::assign_object_ids(_pool).await?;
    crate::account::sync::install(_pool).await?;
    // A connector that predates its object id never reached the service:
    // it leaves now, under the id the service accepts.
    if named > 0 {
        if let Err(error) = crate::account::sync::enqueue_existing(_pool, "connectors", "1").await {
            tracing::warn!(code = %error.code, "connector definitions not queued again");
        }
    }
    crate::diagnostics::mark("migrations");

    Ok(())
}

/// Split a migration file into statements without cutting a trigger in half.
///
/// The runner has always split files on `;`, which is why migration comments
/// may not contain one. A `CREATE TRIGGER ... BEGIN ... END;` body carries
/// semicolons of its own, so this splitter counts `BEGIN` / `END` nesting
/// (case-insensitively, on word boundaries) and only ends a statement at a
/// `;` that sits outside such a block. Comment lines starting with `--` are
/// dropped first, so a word like END in prose does not count.
pub fn split_sql_statements(sql: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut depth: usize = 0;
    for raw_line in sql.lines() {
        let line = raw_line.trim();
        if line.starts_with("--") {
            continue;
        }
        for token in line.split_inclusive(';') {
            let (body, terminated) = match token.strip_suffix(';') {
                Some(body) => (body, true),
                None => (token, false),
            };
            for word in body.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
                if word.eq_ignore_ascii_case("begin") {
                    depth += 1;
                } else if word.eq_ignore_ascii_case("end") {
                    depth = depth.saturating_sub(1);
                }
            }
            current.push_str(body);
            if terminated {
                if depth == 0 {
                    let statement = current.trim().to_string();
                    if !statement.is_empty() {
                        statements.push(statement);
                    }
                    current.clear();
                } else {
                    current.push(';');
                }
            }
        }
        current.push('\n');
    }
    let tail = current.trim().to_string();
    if !tail.is_empty() {
        statements.push(tail);
    }
    statements
}

async fn index_exists(pool: &SqlitePool, index: &str) -> Result<bool, sqlx::error::Error> {
    let row = query("SELECT 1 FROM sqlite_master WHERE type = 'index' AND name = ?")
        .bind(index)
        .fetch_optional(pool)
        .await?;
    Ok(row.is_some())
}

async fn ensure_column(
    pool: &SqlitePool,
    table: &str,
    column: &str,
    definition: &str,
) -> Result<(), sqlx::error::Error> {
    let pragma = format!("PRAGMA table_info({table})");
    let rows = query(sqlx::sql_str::AssertSqlSafe(pragma.as_str()))
        .fetch_all(pool)
        .await?;
    let exists = rows.iter().any(|row| {
        use sqlx::row::Row;
        row.get::<String, _>("name") == column
    });
    if !exists {
        let alter = format!("ALTER TABLE {table} ADD COLUMN {column} {definition}");
        match query(sqlx::sql_str::AssertSqlSafe(alter.as_str()))
            .execute(pool)
            .await
        {
            Ok(_) => {}
            Err(error) if is_duplicate_column_error(&error, column) => {}
            Err(error) => return Err(error),
        }
    }
    Ok(())
}

fn is_duplicate_column_error(error: &sqlx::error::Error, column: &str) -> bool {
    let message = error.to_string().to_lowercase();
    message.contains("duplicate column name") && message.contains(&column.to_lowercase())
}

async fn drop_index_if_exists(pool: &SqlitePool, index: &str) -> Result<(), sqlx::error::Error> {
    let sql = format!("DROP INDEX IF EXISTS {}", quote_sqlite_identifier(index));
    query(sqlx::sql_str::AssertSqlSafe(sql.as_str()))
        .execute(pool)
        .await?;
    Ok(())
}

fn quote_sqlite_identifier(identifier: &str) -> String {
    format!("\"{}\"", identifier.replace('"', "\"\""))
}

#[cfg(test)]
mod split_tests {
    use super::{applied_migrations, run_migrations, split_sql_statements};

    #[tokio::test]
    async fn every_file_is_recorded_once_and_a_second_run_replays_nothing() {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("memory db");
        run_migrations(&pool).await.expect("first run");
        let first = applied_migrations(&pool).await.expect("ledger");
        assert!(first.iter().any(|(name, _)| name == "001_init.sql"));
        assert!(first.iter().any(|(name, _)| name == "020_search.sql"));
        assert!(first
            .iter()
            .any(|(name, _)| name == "021_egress_ledger.sql"));
        run_migrations(&pool).await.expect("second run");
        let second = applied_migrations(&pool).await.expect("ledger");
        assert_eq!(first, second, "a recorded file is not replayed");
    }

    /// Lot C6.4: a library at 088 (its runs and mirrors without the
    /// sandbox mark) takes 089 at its next launch: both columns appear once,
    /// a run it already had reads NULL (unknown, never "sandboxed"), and a
    /// launch after that replays nothing.
    #[tokio::test]
    async fn a_library_at_088_takes_089_and_its_old_runs_read_unknown() {
        use sqlx::query::query;
        use sqlx::row::Row as _;
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("memory db");
        run_migrations(&pool).await.expect("first run");
        // Back to 088: the synchronisation triggers of an 088 build (which
        // never named the mark, so their recorded set differs), then the two
        // columns gone and 089 out of the ledger.
        let naming: Vec<String> = query(
            "SELECT name FROM sqlite_master WHERE type = 'trigger' AND sql LIKE '%sandboxed%'",
        )
        .fetch_all(&pool)
        .await
        .expect("triggers")
        .iter()
        .map(|row| row.get("name"))
        .collect();
        assert!(
            naming.contains(&"account_sync_code_run_mirrors_insert".to_string()),
            "{naming:?}"
        );
        for name in &naming {
            query(sqlx::sql_str::AssertSqlSafe(format!("DROP TRIGGER {name}")))
                .execute(&pool)
                .await
                .expect(name);
        }
        query("DELETE FROM schema_migrations WHERE name = 'account_sync_triggers'")
            .execute(&pool)
            .await
            .expect("trigger ledger");
        for table in ["code_runs", "code_run_mirrors"] {
            query(sqlx::sql_str::AssertSqlSafe(format!(
                "ALTER TABLE {table} DROP COLUMN sandboxed"
            )))
            .execute(&pool)
            .await
            .expect(table);
        }
        query("DELETE FROM schema_migrations WHERE name = '089_code_run_sandbox.sql'")
            .execute(&pool)
            .await
            .expect("ledger");
        query(
            "INSERT INTO code_runs (id, folder, engine, mode, status, source, created_at, updated_at)
             VALUES ('r1', '/tmp/p', 'hermes', 'build', 'completed', 'cli',
                     '2026-11-17T00:00:00Z', '2026-11-17T00:00:00Z')",
        )
        .execute(&pool)
        .await
        .expect("a run of the 088 library");
        run_migrations(&pool).await.expect("the launch after");
        for table in ["code_runs", "code_run_mirrors"] {
            let count: i64 = query(sqlx::sql_str::AssertSqlSafe(format!(
                "SELECT count(*) AS n FROM pragma_table_info('{table}') WHERE name = 'sandboxed'"
            )))
            .fetch_one(&pool)
            .await
            .expect(table)
            .get("n");
            assert_eq!(count, 1, "{table}");
        }
        let mark: Option<i64> = query("SELECT sandboxed FROM code_runs WHERE id = 'r1'")
            .fetch_one(&pool)
            .await
            .expect("the old run")
            .get("sandboxed");
        assert_eq!(mark, None, "an old run is unknown, never sandboxed");
        // Its mirrors' synchronisation carries the mark again.
        let insert: String = query(
            "SELECT sql FROM sqlite_master WHERE name = 'account_sync_code_run_mirrors_insert'",
        )
        .fetch_one(&pool)
        .await
        .expect("the mirrors' trigger")
        .get("sql");
        assert!(insert.contains("sandboxed"), "{insert}");
        let ledger = applied_migrations(&pool).await.expect("ledger");
        assert_eq!(
            ledger
                .iter()
                .filter(|(name, _)| name == "089_code_run_sandbox.sql")
                .count(),
            1
        );
        run_migrations(&pool).await.expect("a third launch");
        assert_eq!(applied_migrations(&pool).await.expect("ledger"), ledger);
    }

    /// Lot C8.2: a library at 089 takes 086 at its next launch, and its
    /// journal is appended to only: the next number linked to the last
    /// hash, never an update, a delete, a replace, a gap or a broken link;
    /// a run with a journal is never replaced, and a resumed run's insert
    /// still passes. The journal goes with its run, never alone.
    #[tokio::test]
    async fn a_library_at_089_takes_086_and_its_journal_is_appended_to_only() {
        use sqlx::query::query;
        use sqlx::row::Row as _;
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("memory db");
        sqlx::query::query("PRAGMA foreign_keys = ON")
            .execute(&pool)
            .await
            .expect("foreign keys");
        run_migrations(&pool).await.expect("first run");
        // Back to 089: the table and its triggers gone, 086 out of the ledger.
        for trigger in [
            "code_run_events_next_only",
            "code_run_events_never_rewritten",
            "code_run_events_kept",
            "code_run_events_run_never_replaced",
        ] {
            query(sqlx::sql_str::AssertSqlSafe(format!(
                "DROP TRIGGER {trigger}"
            )))
            .execute(&pool)
            .await
            .expect(trigger);
        }
        for table in [
            "code_run_events",
            "code_run_event_keys",
            "code_run_event_losses",
            "code_run_event_follows",
        ] {
            query(sqlx::sql_str::AssertSqlSafe(format!("DROP TABLE {table}")))
                .execute(&pool)
                .await
                .expect(table);
        }
        query("DELETE FROM schema_migrations WHERE name = '086_code_run_events.sql'")
            .execute(&pool)
            .await
            .expect("ledger");
        let insert_run = "INSERT INTO code_runs (id, folder, engine, mode, status, source, created_at, updated_at)
             VALUES ('r1', '/tmp/p', 'hermes', 'build', 'completed', 'cli',
                     '2026-11-19T00:00:00Z', '2026-11-19T00:00:00Z')";
        query(insert_run)
            .execute(&pool)
            .await
            .expect("a run of the 089 library");
        run_migrations(&pool).await.expect("the launch after");
        let zeros = "0".repeat(64);
        let h1 = "1".repeat(64);
        let h2 = "2".repeat(64);
        let put = |seq: i64, prev: String, hash: String| {
            let pool = pool.clone();
            async move {
                query(
                    "INSERT INTO code_run_events (run_id, seq, type, at, body, prev_hash, hash)
                     VALUES ('r1', ?1, 'run.started', '2026-11-19T00:00:00.000Z', '{}', ?2, ?3)",
                )
                .bind(seq)
                .bind(prev)
                .bind(hash)
                .execute(&pool)
                .await
            }
        };
        assert!(put(2, zeros.clone(), h1.clone()).await.is_err(), "a gap");
        assert!(
            put(1, h2.clone(), h1.clone()).await.is_err(),
            "a first row linked to something"
        );
        put(1, zeros.clone(), h1.clone())
            .await
            .expect("the first row");
        assert!(
            put(2, zeros.clone(), h2.clone()).await.is_err(),
            "a broken link"
        );
        assert!(
            put(1, zeros.clone(), h2.clone()).await.is_err(),
            "the same number again"
        );
        put(2, h1.clone(), h2.clone()).await.expect("the next row");
        let refused = |sql: &'static str| {
            let pool = pool.clone();
            async move {
                let error = query(sql).execute(&pool).await.expect_err(sql);
                assert!(
                    error.to_string().contains("appended to only")
                        || error.to_string().contains("never replaced"),
                    "{sql}: {error}"
                );
            }
        };
        refused("UPDATE code_run_events SET body = '{\"x\":1}' WHERE seq = 1").await;
        refused("UPDATE code_run_events SET hash = prev_hash").await;
        refused("DELETE FROM code_run_events WHERE seq = 2").await;
        refused(
            "INSERT OR REPLACE INTO code_run_events (run_id, seq, type, at, body, prev_hash, hash)
             VALUES ('r1', 2, 'x', 'y', '{}', '1111111111111111111111111111111111111111111111111111111111111111',
                     '3333333333333333333333333333333333333333333333333333333333333333')",
        )
        .await;
        refused(
            "INSERT OR REPLACE INTO code_runs (id, folder, engine, mode, status, source, created_at, updated_at)
             VALUES ('r1', '/tmp/q', 'hermes', 'build', 'running', 'cli', 'a', 'b')",
        )
        .await;
        // A resumed run's insert (runs::create) passes, and changes nothing.
        query(
            "INSERT INTO code_runs (id, folder, engine, mode, status, source, created_at, updated_at)
             SELECT 'r1', '/tmp/q', 'hermes', 'build', 'running', 'cli', 'a', 'b'
             WHERE NOT EXISTS (SELECT 1 FROM code_runs WHERE id = 'r1')
             ON CONFLICT(id) DO NOTHING",
        )
        .execute(&pool)
        .await
        .expect("a resumed run");
        let count: i64 = query("SELECT count(*) AS n FROM code_run_events WHERE run_id = 'r1'")
            .fetch_one(&pool)
            .await
            .expect("count")
            .get("n");
        assert_eq!(count, 2);
        // The journal goes with its run.
        query("DELETE FROM code_runs WHERE id = 'r1'")
            .execute(&pool)
            .await
            .expect("the run removed");
        let count: i64 = query("SELECT count(*) AS n FROM code_run_events")
            .fetch_one(&pool)
            .await
            .expect("count")
            .get("n");
        assert_eq!(count, 0);
        let ledger = applied_migrations(&pool).await.expect("ledger");
        assert_eq!(
            ledger
                .iter()
                .filter(|(name, _)| name == "086_code_run_events.sql")
                .count(),
            1
        );
        run_migrations(&pool).await.expect("a third launch");
        assert_eq!(applied_migrations(&pool).await.expect("ledger"), ledger);
    }

    /// A file replayed after its column landed (a crash before the ledger
    /// row, a second runner, an edited comment) must not stop the app from
    /// opening: 111 opens with its header comment, then the `ALTER`.
    #[tokio::test]
    async fn a_file_that_opens_with_a_comment_tolerates_its_column_already_there() {
        let pool = sqlx_sqlite::SqlitePoolOptions::new()
            .max_connections(1)
            .connect("sqlite::memory:")
            .await
            .expect("memory db");
        run_migrations(&pool).await.expect("first run");
        sqlx::query::query(
            "DELETE FROM schema_migrations WHERE name = '111_media_job_project.sql'",
        )
        .execute(&pool)
        .await
        .expect("forget 111");
        run_migrations(&pool)
            .await
            .expect("111 replays over its own column");
    }

    #[test]
    fn a_trigger_body_stays_in_one_statement() {
        let sql = "-- a comment with a ; in it\n\
                   CREATE TABLE t (id TEXT);\n\
                   CREATE TRIGGER IF NOT EXISTS t_ai AFTER INSERT ON t BEGIN\n\
                     DELETE FROM u WHERE id = new.id;\n\
                     INSERT INTO u(id) VALUES (new.id);\n\
                   END;\n\
                   INSERT INTO t(id) SELECT 'x' WHERE 0;";
        let statements = split_sql_statements(sql);
        assert_eq!(statements.len(), 3, "{statements:#?}");
        assert!(statements[1].starts_with("CREATE TRIGGER"));
        assert!(statements[1].trim_end().ends_with("END"));
        assert_eq!(statements[1].matches(';').count(), 2);
        assert!(statements[2].starts_with("INSERT INTO t"));
    }

    #[test]
    fn the_search_migration_splits_into_whole_statements() {
        let statements = split_sql_statements(include_str!("../../migrations/020_search.sql"));
        let triggers = statements
            .iter()
            .filter(|s| s.starts_with("CREATE TRIGGER"))
            .count();
        let tables = statements
            .iter()
            .filter(|s| s.starts_with("CREATE VIRTUAL TABLE"))
            .count();
        assert_eq!(tables, 4);
        assert_eq!(triggers, 12);
        assert!(statements
            .iter()
            .filter(|s| s.starts_with("CREATE TRIGGER"))
            .all(|s| s.trim_end().ends_with("END")));
    }
}

#[cfg(test)]
mod added_column_tests {
    use super::added_column;

    #[test]
    fn the_added_column_is_read_from_an_alter_statement() {
        assert_eq!(
            added_column("ALTER TABLE shot_lists ADD COLUMN script_hash TEXT"),
            Some("script_hash")
        );
        assert_eq!(added_column("alter table t add \"c\" INTEGER"), Some("c"));
        assert_eq!(added_column("ALTER TABLE t RENAME TO u"), None);
        assert_eq!(added_column("CREATE TABLE t (c TEXT)"), None);
        assert_eq!(
            added_column(
                "-- why\n--\n  -- more\nALTER TABLE media_jobs ADD COLUMN project_id TEXT"
            ),
            Some("project_id")
        );
        assert_eq!(added_column("-- only a comment"), None);
    }
}
