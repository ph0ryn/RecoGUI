//! Single-instance control for the desktop application.
//!
//! A second launch must never open the same database. The first process holds an operating-system
//! file lock next to the database; a later launch sees the lock, brings the existing application to
//! the front and exits.

use std::{
    fs::{File, OpenOptions, TryLockError},
    path::{Path, PathBuf},
};

use thiserror::Error;

const LOCK_FILE_NAME: &str = ".reco-gui.lock";

#[derive(Debug, Error)]
pub enum SingleInstanceError {
    #[error("the database path has no parent directory")]
    MissingDirectory,
    #[error("failed to access the single-instance lock: {0}")]
    Io(#[from] std::io::Error),
}

#[derive(Debug)]
pub enum InstanceLock {
    Acquired(InstanceGuard),
    AlreadyRunning { activated: bool },
}

#[derive(Debug)]
pub struct InstanceGuard {
    // Holding the open file keeps the advisory lock for the lifetime of the process.
    _lock: File,
    path: PathBuf,
}

impl InstanceGuard {
    #[must_use]
    pub fn path(&self) -> &Path {
        &self.path
    }
}

/// Takes the single-instance lock beside `database_path`.
pub fn acquire(database_path: &Path) -> Result<InstanceLock, SingleInstanceError> {
    acquire_with(database_path, activate_existing_application)
}

/// Takes the single-instance lock and runs `activate` when another process already holds it.
pub fn acquire_with(
    database_path: &Path,
    activate: impl FnOnce() -> bool,
) -> Result<InstanceLock, SingleInstanceError> {
    let directory = database_path
        .parent()
        .ok_or(SingleInstanceError::MissingDirectory)?;
    std::fs::create_dir_all(directory)?;
    let path = directory.join(LOCK_FILE_NAME);
    let lock = OpenOptions::new()
        .create(true)
        .read(true)
        .write(true)
        .truncate(false)
        .open(&path)?;
    match lock.try_lock() {
        Ok(()) => Ok(InstanceLock::Acquired(InstanceGuard { _lock: lock, path })),
        // The lock file is intentionally left in place: unlinking it would let a third process
        // create a new inode and lock that instead of the held one.
        Err(TryLockError::WouldBlock) => Ok(InstanceLock::AlreadyRunning {
            activated: activate(),
        }),
        Err(TryLockError::Error(error)) => Err(SingleInstanceError::Io(error)),
    }
}

#[cfg(target_os = "macos")]
fn activate_existing_application() -> bool {
    use objc2_app_kit::{NSApplicationActivationOptions, NSRunningApplication};
    use objc2_foundation::NSString;

    let identifier = NSString::from_str(reco_core::APPLICATION_ID);
    let applications = NSRunningApplication::runningApplicationsWithBundleIdentifier(&identifier);
    applications.iter().any(|application| {
        application.activateWithOptions(NSApplicationActivationOptions::ActivateAllWindows)
    })
}

#[cfg(not(target_os = "macos"))]
fn activate_existing_application() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_launch_detects_the_running_instance() {
        let temporary = tempfile::tempdir().unwrap();
        let database = temporary.path().join("reco.sqlite3");

        let first = acquire_with(&database, || false).unwrap();
        let InstanceLock::Acquired(guard) = first else {
            panic!("the first launch must acquire the lock");
        };
        let lock_path = guard.path().to_path_buf();

        let second = acquire_with(&database, || false).unwrap();
        assert!(matches!(
            second,
            InstanceLock::AlreadyRunning { activated: false }
        ));
        assert_eq!(lock_path, temporary.path().join(LOCK_FILE_NAME));
        assert!(lock_path.is_file());
    }

    #[test]
    fn releasing_the_lock_allows_a_new_launch() {
        let temporary = tempfile::tempdir().unwrap();
        let database = temporary.path().join("reco.sqlite3");

        let first = acquire_with(&database, || false).unwrap();
        assert!(matches!(first, InstanceLock::Acquired(_)));
        drop(first);

        let second = acquire_with(&database, || false).unwrap();
        assert!(matches!(second, InstanceLock::Acquired(_)));
    }

    #[test]
    fn activation_runs_only_when_an_instance_holds_the_lock() {
        let temporary = tempfile::tempdir().unwrap();
        let database = temporary.path().join("reco.sqlite3");

        let first = acquire_with(&database, || panic!("no running instance")).unwrap();

        let second = acquire_with(&database, || true).unwrap();
        assert!(matches!(
            second,
            InstanceLock::AlreadyRunning { activated: true }
        ));

        drop(first);
    }

    #[test]
    fn missing_parent_directory_is_reported() {
        assert!(matches!(
            acquire_with(Path::new("/"), || false),
            Err(SingleInstanceError::MissingDirectory)
        ));
    }
}
