//! Atomic byte blobs used to recover application state after the platform
//! kills the process.
//!
//! Android may reclaim a backgrounded process at any time. The framework
//! hands a saved `Bundle` back to the activity, but winit 0.30 does not
//! forward android-activity's `StateLoader` before `Program::boot`, so the
//! portable path is a private file with an application-owned version header.
//!
//! Writes go through a temporary file and a rename, so a crash between the
//! write and the rename never leaves a half-written blob behind.

use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// Writes `bytes` to `dir/name`, replacing any previous blob.
pub(crate) fn save(dir: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let path = dir.join(name);
    let temporary = dir.join(format!(".{name}.tmp"));

    {
        let mut file = fs::File::create(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }

    // `rename` replaces the destination on Unix. Windows refuses to replace an
    // existing file, so remove it first; the temporary file still holds the
    // complete blob if the removal succeeds but the rename fails.
    if cfg!(windows) && path.exists() {
        fs::remove_file(&path)?;
    }

    fs::rename(&temporary, &path)?;

    Ok(())
}

/// Reads `dir/name`, reporting a missing blob as `None` instead of an error.
pub(crate) fn load(dir: &Path, name: &str) -> io::Result<Option<Vec<u8>>> {
    match fs::read(dir.join(name)) {
        Ok(bytes) => Ok(Some(bytes)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

/// Removes `dir/name` if it exists.
pub(crate) fn clear(dir: &Path, name: &str) -> io::Result<()> {
    match fs::remove_file(dir.join(name)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(error),
    }
}

#[cfg(test)]
mod tests {
    use super::{clear, load, save};
    use std::fs;
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn scratch_directory(name: &str) -> PathBuf {
        let nonce = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is after the Unix epoch")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "iced-state-store-{name}-{}-{nonce}",
            std::process::id()
        ));

        fs::create_dir_all(&path).expect("the scratch directory is writable");
        path
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = scratch_directory("round-trip");

        save(&dir, "state.bin", b"hello").expect("the blob is written");
        assert_eq!(
            load(&dir, "state.bin").expect("the blob is readable"),
            Some(b"hello".to_vec())
        );

        fs::remove_dir_all(dir).expect("the scratch directory is removed");
    }

    #[test]
    fn missing_blob_loads_as_none() {
        let dir = scratch_directory("missing");

        assert_eq!(
            load(&dir, "state.bin").expect("a missing blob is not an error"),
            None
        );

        fs::remove_dir_all(dir).expect("the scratch directory is removed");
    }

    #[test]
    fn save_replaces_the_previous_blob() {
        let dir = scratch_directory("replace");

        save(&dir, "state.bin", b"first").expect("the first blob is written");
        save(&dir, "state.bin", b"second")
            .expect("the second blob replaces it");

        assert_eq!(
            load(&dir, "state.bin").expect("the blob is readable"),
            Some(b"second".to_vec())
        );

        fs::remove_dir_all(dir).expect("the scratch directory is removed");
    }

    #[test]
    fn clear_is_idempotent() {
        let dir = scratch_directory("clear");

        save(&dir, "state.bin", b"value").expect("the blob is written");
        clear(&dir, "state.bin").expect("the blob is removed");
        clear(&dir, "state.bin").expect("removing a missing blob succeeds");

        assert_eq!(load(&dir, "state.bin").expect("the blob is gone"), None);

        fs::remove_dir_all(dir).expect("the scratch directory is removed");
    }
}
