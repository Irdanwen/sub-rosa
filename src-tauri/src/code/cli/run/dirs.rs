//! The folders a run reads as the app does: the data folder of this build,
//! the config folder, the platform's data base. Moved out of `run.rs` as is.

use std::path::{Path, PathBuf};

/// This build's data folder, as the app computes it (`app_paths::app_data_dir`).
#[must_use]
pub fn default_data_dir() -> Option<PathBuf> {
    let base = platform_data_base()?;
    Some(crate::app_paths::app_data_dir_for_build(
        base.join(crate::carpe_diem::branding::BUNDLE_IDENTIFIER),
        cfg!(debug_assertions),
        crate::app_paths::use_prod_data_dir(),
    ))
}

/// The app's config folder (`carpe-diem.json`), which the app does not split
/// by build.
pub(in crate::code::cli) fn default_config_dir() -> Option<PathBuf> {
    if let Some(dir) = CONFIG_DIR.get() {
        return Some(dir.clone());
    }
    let base = if cfg!(any(target_os = "macos", windows)) {
        platform_data_base()?
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .filter(|dir| !dir.is_empty())
            .map(PathBuf::from)
            .or_else(|| home().map(|home| home.join(".config")))?
    };
    Some(base.join(crate::carpe_diem::branding::BUNDLE_IDENTIFIER))
}

/// The configuration folder a service set for its runs (lot C6.4).
static CONFIG_DIR: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

pub(in crate::code::cli) fn use_config_dir(dir: &Path) {
    let _ = CONFIG_DIR.set(dir.to_path_buf());
}

pub(in crate::code::cli) fn platform_data_base_of() -> Option<PathBuf> {
    platform_data_base()
}

/// Tauri's `data_dir()`: Application Support, Roaming AppData, or the XDG
/// data folder.
fn platform_data_base() -> Option<PathBuf> {
    if cfg!(target_os = "macos") {
        return home().map(|home| home.join("Library").join("Application Support"));
    }
    if cfg!(windows) {
        return std::env::var_os("APPDATA").map(PathBuf::from);
    }
    std::env::var_os("XDG_DATA_HOME")
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
        .or_else(|| home().map(|home| home.join(".local").join("share")))
}

fn home() -> Option<PathBuf> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .filter(|home| !home.is_empty())
        .map(PathBuf::from)
}
