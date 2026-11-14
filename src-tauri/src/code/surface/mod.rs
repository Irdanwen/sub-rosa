//! What Code mode's surface asks of the app itself (palier P2 of the Code
//! plan): the person's terminal (C2.4), the run's mode (C2.5), and the
//! person's files and editor (C2.6). Desktop only, like every code command
//! (`src-tauri/tests/shared_commands.rs`).

pub mod files;
pub mod modes;
pub mod repos;
pub mod terminal;
