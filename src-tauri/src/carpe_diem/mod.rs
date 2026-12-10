//! Carpe Diem distribution flavor for the Sub Rosa fork.
//!
//! Everything specific to the fork lives here to concentrate the diff against
//! upstream June: brand identifiers ([`branding`]), the Carpe Diem settings
//! store + IPC ([`settings`]), the prompt-cache ledger ([`cache_stats`]),
//! the `june-api` sidecar manager ([`sidecar`])
//! that turns runtime settings into a locally spawned backend, the media
//! proxy ([`media`]) behind the Studio views, the durable runner
//! ([`jobs`]) that carries asynchronous generations through a suspension, and
//! the tracker a user's report reaches ([`issue_reports`]), and the native
//! merge of a zone retouch back into its source ([`zone`]), and the voices a
//! person clones from a sample of their own ([`voices`], ADR-0077).

mod artifact_format;
pub mod billing;
pub mod branding;
pub mod cache_stats;
pub mod chat_media;
pub mod issue_reports;
pub mod issued;
pub mod jobs;
pub mod local_session;
pub mod low_balance;
pub mod media;
pub mod media_protocol;
#[cfg(desktop)]
mod orphan;
pub mod posters;
pub mod settings;
pub mod sidecar;
pub mod stream_usage;
pub mod voices;
pub mod workflow_cache;
pub mod workflow_embed;
pub mod workflow_history;
pub mod workflow_runs;
pub mod workflow_versions;
pub mod zone;
