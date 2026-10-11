use std::{
    fs::{File, OpenOptions, TryLockError},
    path::PathBuf,
};

use super::error::CoreError;

pub(super) struct RuntimeGuard(File);

impl RuntimeGuard {
    pub async fn acquire(database: PathBuf) -> Result<(Self, bool), CoreError> {
        tokio::task::spawn_blocking(move || {
            if let Some(parent) = database.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let file = OpenOptions::new()
                .create(true)
                .truncate(false)
                .write(true)
                .read(true)
                .open(database.with_extension("runtime.lock"))?;
            let recover = match file.try_lock() {
                Ok(()) => true,
                Err(TryLockError::WouldBlock) => {
                    // shortcut: recovery waits for all interfaces to exit; use per-session ownership if live recovery is needed.
                    file.lock_shared()?;
                    false
                }
                Err(TryLockError::Error(error)) => return Err(CoreError::Io(error)),
            };
            Ok((Self(file), recover))
        })
        .await
        .map_err(|error| CoreError::BlockingTask(error.to_string()))?
    }

    pub fn share(&self) -> Result<(), CoreError> {
        self.0.lock_shared()?;
        Ok(())
    }
}
