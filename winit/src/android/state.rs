//! Process-death recovery: one blob in the app-private files directory.

use crate::android::error::PlatformError;
use crate::state_store;

const STATE_FILE: &str = "iced-state.bin";

/// Persists `bytes` atomically.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the files directory is unavailable or the
/// write fails.
pub fn save_state(bytes: &[u8]) -> Result<(), PlatformError> {
    let directory = crate::android::service::files_dir().ok_or_else(|| {
        PlatformError::Rejected(String::from(
            "the application files directory is unavailable",
        ))
    })?;

    state_store::save(&directory, STATE_FILE, bytes).map_err(|error| {
        PlatformError::Rejected(format!("cannot save state: {error}"))
    })
}

/// Returns the persisted blob, or `None`.
pub fn load_state() -> Option<Vec<u8>> {
    let directory = crate::android::service::files_dir()?;

    match state_store::load(&directory, STATE_FILE) {
        Ok(state) => state,
        Err(error) => {
            log::warn!("Android state: cannot read the saved state: {error}");
            None
        }
    }
}

/// Removes the persisted blob.
///
/// # Errors
///
/// [`PlatformError::Rejected`] when the files directory is unavailable or the
/// file cannot be removed.
pub fn clear_state() -> Result<(), PlatformError> {
    let directory = crate::android::service::files_dir().ok_or_else(|| {
        PlatformError::Rejected(String::from(
            "the application files directory is unavailable",
        ))
    })?;

    state_store::clear(&directory, STATE_FILE).map_err(|error| {
        PlatformError::Rejected(format!("cannot clear state: {error}"))
    })
}
